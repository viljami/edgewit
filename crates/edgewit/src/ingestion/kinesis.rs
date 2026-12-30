//! Reads one shard of an Amazon Kinesis stream from the place it is told to (ADR 0493), over the service's JSON API. It
//! keeps no lease and no checkpoint there: who reads knows where it is.
//! <https://docs.aws.amazon.com/kinesis/latest/APIReference/>

use std::time::Duration;

use axum::{
    body::Bytes,
    http::{Method, Uri},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use edgewit_core::ingestion::Next;
use edgewit_kafka::Error;
use edgewit_objectstore::{http, s3::Credentials};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, sleep_until};

use crate::outbound::aws::signature;

/// The service, and the version of its API.
const TARGET: &str = "Kinesis_20131202";

/// The most records of one answer, which is the most that Kinesis gives.
const RECORDS: u32 = 10_000;

/// How far apart requests for records are at least: a shard answers five in a second, to all who read it.
const APART: Duration = Duration::from_millis(250);

/// What Kinesis calls a refusal that is over after a while.
const BUSY: [&str; 4] = [
    "ProvisionedThroughputExceededException",
    "LimitExceededException",
    "KMSThrottlingException",
    "ThrottlingException",
];
/// What it calls that an iterator is older than five minutes.
const EXPIRED: &str = "ExpiredIteratorException";

/// The stream to read, and as whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub stream: String,
    pub region: String,
    pub credentials: Credentials,
    /// Where the service is, if it is not that of AWS.
    pub endpoint: Option<String>,
}

impl Source {
    fn url(&self) -> Result<Uri, Error> {
        let url = self.endpoint.clone().map_or_else(|| self.of_aws(), Ok)?;
        let read = url.parse::<Uri>().ok();
        read.filter(|url| url.host().is_some() && url.scheme().is_some())
            .ok_or_else(|| failed(format!("invalid endpoint [{url}]")))
    }

    /// Where AWS has the service in the region.
    fn of_aws(&self) -> Result<String, Error> {
        let region = &self.region;
        let is_plain = |letter: u8| letter.is_ascii_alphanumeric() || letter == b'-';
        if !region.bytes().all(is_plain) {
            return Err(failed(format!("invalid region [{region}]")));
        }
        let is_china = region.starts_with("cn-");
        let domain = if is_china {
            "amazonaws.com.cn"
        } else {
            "amazonaws.com"
        };
        Ok(format!("https://kinesis.{region}.{domain}/"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub number: String,
    /// When it came to Kinesis, in milliseconds since 1970.
    pub timestamp: i64,
    pub data: Bytes,
}

/// What a shard had from a place on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fetched {
    pub records: Vec<Record>,
    /// Whether there are more.
    pub is_behind: bool,
}

/// Where in the shard the next request reads.
#[derive(Debug)]
struct Iterator {
    next: Next,
    /// `None` when the shard was split or merged, and all of it is read.
    token: Option<String>,
}

/// Reads a shard.
#[derive(Debug)]
pub struct Consumer {
    source: Source,
    url: Uri,
    shard: String,
    iterator: Option<Iterator>,
    /// When the next request may be sent, if the last answer had records, and when it was sent.
    asked: Option<Instant>,
    /// Whether there was more after the last answer.
    is_behind: bool,
}

/// Why Kinesis gave no answer.
enum Refusal {
    /// It says that it will later.
    Busy(String),
    Expired,
    Other(String),
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Busy(why) | Refusal::Other(why) => failed(why),
            Refusal::Expired => failed("the iterator expired"),
        }
    }
}

fn failed(why: impl Into<String>) -> Error {
    Error::Failed(why.into())
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Described {
    stream_description: Description,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Description {
    shards: Vec<Shard>,
    has_more_shards: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Shard {
    shard_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Pointed {
    shard_iterator: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Got {
    records: Vec<GotRecord>,
    next_shard_iterator: Option<String>,
    #[serde(default)]
    millis_behind_latest: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct GotRecord {
    sequence_number: String,
    /// In seconds since 1970.
    #[serde(default)]
    approximate_arrival_timestamp: f64,
    data: String,
}

impl TryFrom<GotRecord> for Record {
    type Error = Error;

    fn try_from(got: GotRecord) -> Result<Self, Error> {
        let data = STANDARD.decode(&got.data);
        let data = data.map_err(|why| failed(format!("a record cannot be read: {why}")))?;
        Ok(Self {
            number: got.sequence_number,
            timestamp: millis(got.approximate_arrival_timestamp),
            data: data.into(),
        })
    }
}

/// `seconds` in milliseconds, to the nearest one.
fn millis(seconds: f64) -> i64 {
    let time = Duration::try_from_secs_f64(seconds + 0.0005).unwrap_or_default();
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

impl Consumer {
    /// Finds the shard with the name `part`, or without one, or when it is gone, the shard with the number `number` as
    /// Kinesis lists them.
    ///
    /// # Errors
    ///
    /// Kinesis refuses, or the stream has no such shard.
    pub async fn connect(source: Source, number: u32, part: Option<&str>) -> Result<Self, Error> {
        let mut consumer = Self {
            url: source.url()?,
            source,
            shard: String::new(),
            iterator: None,
            asked: None,
            is_behind: false,
        };
        let mut shards = consumer.shards().await?;
        let named = shards.iter().position(|shard| Some(shard.as_str()) == part);
        let place = named.or(usize::try_from(number).ok());
        let Some(place) = place.filter(|place| *place < shards.len()) else {
            return Err(failed(format!(
                "stream [{}] does not have shard [{number}]",
                consumer.source.stream
            )));
        };
        consumer.shard = shards.swap_remove(place);
        Ok(consumer)
    }

    /// The name of the shard.
    pub fn shard(&self) -> &str {
        &self.shard
    }

    async fn shards(&self) -> Result<Vec<String>, Error> {
        let mut shards: Vec<String> = Vec::new();
        loop {
            let mut body = json!({"StreamName": self.source.stream});
            if let Some(last) = shards.last() {
                body["ExclusiveStartShardId"] = json!(last);
            }
            let described: Described = self.ask("DescribeStream", &body).await?;
            let page = described.stream_description;
            shards.extend(page.shards.into_iter().map(|shard| shard.shard_id));
            if !page.has_more_shards {
                return Ok(shards);
            }
        }
    }

    /// The records from `next` on: those that are there. A reader that has all of them waits for `wait` before it asks again.
    ///
    /// # Errors
    ///
    /// Kinesis does not answer, or refuses.
    pub async fn fetch(&mut self, next: &Next, wait: Duration) -> Result<Fetched, Error> {
        if let Some(asked) = self.asked {
            let apart = if self.is_behind {
                APART
            } else {
                wait.max(APART)
            };
            sleep_until(asked + apart).await;
        }
        self.asked = Some(Instant::now());
        match self.get(next).await {
            Ok(got) => self.takes(got),
            Err(Refusal::Busy(why)) => {
                tracing::debug!("shard [{}] is busy: {why}", self.shard);
                sleep(wait).await;
                Ok(Fetched {
                    is_behind: self.is_behind,
                    ..Fetched::default()
                })
            }
            Err(refusal) => Err(refusal.into()),
        }
    }

    /// Asks for the records from `next` on. `None` when there will never be any.
    async fn get(&mut self, next: &Next) -> Result<Option<Got>, Refusal> {
        if self.iterator.as_ref().is_none_or(|at| at.next != *next) {
            self.goes_to(next).await?;
        }
        match self.get_there().await {
            // It was paused, or slow.
            Err(Refusal::Expired) => {
                self.goes_to(next).await?;
                self.get_there().await
            }
            got => got,
        }
    }

    async fn get_there(&self) -> Result<Option<Got>, Refusal> {
        let token = self.iterator.as_ref().and_then(|at| at.token.as_ref());
        let Some(token) = token else {
            return Ok(None);
        };
        let body = json!({"ShardIterator": token, "Limit": RECORDS});
        self.ask("GetRecords", &body).await.map(Some)
    }

    /// Gets the iterator of `next`.
    async fn goes_to(&mut self, next: &Next) -> Result<(), Refusal> {
        let mut body = json!({"StreamName": self.source.stream, "ShardId": self.shard});
        let (kind, at) = match next {
            Next::Offset(_) | Next::Oldest => ("TRIM_HORIZON", None),
            Next::Since(millis) => {
                let time = Duration::from_millis(u64::try_from(*millis).unwrap_or_default());
                (
                    "AT_TIMESTAMP",
                    Some(("Timestamp", json!(time.as_secs_f64()))),
                )
            }
            Next::At(number) => ("AT_SEQUENCE_NUMBER", Some((NUMBER, json!(number)))),
            Next::After(number) => ("AFTER_SEQUENCE_NUMBER", Some((NUMBER, json!(number)))),
        };
        body["ShardIteratorType"] = json!(kind);
        if let Some((name, value)) = at {
            body[name] = value;
        }
        let pointed: Pointed = self.ask("GetShardIterator", &body).await?;
        self.iterator = Some(Iterator {
            next: next.clone(),
            token: Some(pointed.shard_iterator),
        });
        Ok(())
    }

    fn takes(&mut self, got: Option<Got>) -> Result<Fetched, Error> {
        let Some(got) = got else {
            return Ok(Fetched::default());
        };
        let records = got.records.into_iter().map(Record::try_from);
        let records = records.collect::<Result<Vec<Record>, Error>>()?;
        self.is_behind = got.millis_behind_latest > 0;
        if got.next_shard_iterator.is_none() {
            tracing::info!(
                "shard [{}] of stream [{}] is read to its end: it was split or merged",
                self.shard,
                self.source.stream
            );
            self.is_behind = false;
        }
        if let Some(at) = &mut self.iterator {
            at.token = got.next_shard_iterator;
            if let Some(last) = records.last() {
                at.next = Next::After(last.number.clone());
            }
        }
        Ok(Fetched {
            records,
            is_behind: self.is_behind,
        })
    }

    async fn ask<T: DeserializeOwned>(&self, action: &str, body: &Value) -> Result<T, Refusal> {
        let body = body.to_string().into_bytes();
        let place = ("kinesis", self.source.region.as_str());
        let target = format!("{TARGET}.{action}");
        let headers = signature(
            place,
            &self.source.credentials,
            &Method::POST,
            &self.url,
            &body,
            &[
                ("content-type", "application/x-amz-json-1.1"),
                ("x-amz-target", &target),
            ],
        );
        let headers = headers.map_err(Refusal::Other)?;
        let reply = http::ask(Method::POST, &self.url.to_string(), &headers, body).await;
        let reply = reply.map_err(|why| Refusal::Other(why.to_string()))?;
        if !reply.status.is_success() {
            return Err(refusal(reply.status.as_u16(), &reply.body));
        }
        serde_json::from_slice(&reply.body)
            .map_err(|why| Refusal::Other(format!("the answer to {action} cannot be read: {why}")))
    }
}

/// The field with a sequence number.
const NUMBER: &str = "StartingSequenceNumber";

/// Reads an answer with the status `status` that is an error.
fn refusal(status: u16, body: &[u8]) -> Refusal {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    let text = |names: [&str; 2]| {
        let mut found = names.iter().filter_map(|name| body[*name].as_str());
        found.next().unwrap_or_default()
    };
    let named = text(["__type", "code"]);
    // Some name the service first.
    let kind = named.rsplit('#').next().unwrap_or_default();
    let why = format!("status {status}: {kind}: {}", text(["message", "Message"]));
    if kind == EXPIRED {
        Refusal::Expired
    } else if BUSY.contains(&kind) {
        Refusal::Busy(why)
    } else {
        Refusal::Other(why)
    }
}

#[cfg(test)]
mod tests;
