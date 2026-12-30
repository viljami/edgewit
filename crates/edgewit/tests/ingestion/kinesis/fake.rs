//! A stand-in for Kinesis: the three requests that a reader sends, over HTTP on this machine, from a user whose signature
//! is checked.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use edgewit_objectstore::s3::{
    Credentials,
    sign::{Signed, authorization_for, sha256_hex},
};
use serde_json::{Value, json};
use tokio::{net::TcpListener, runtime::Runtime};

pub const SECRET: &str = "changeme";

/// The most shards of one `DescribeStream`.
const PAGE: usize = 2;

/// One record: when it came, in milliseconds since 1970, and what it is.
type Record = (i64, String);

#[derive(Default)]
struct Shard {
    name: String,
    records: Vec<Record>,
    /// It was split or merged.
    is_closed: bool,
}

#[derive(Default)]
struct Stream {
    shards: Vec<Shard>,
    /// The most records of one answer.
    most: usize,
    /// How often all iterators expired.
    age: u64,
    /// What the next requests for records are refused with.
    refusals: VecDeque<String>,
    /// How many requests for records are answered before it is too busy for any other.
    patience: Option<usize>,
    /// How many requests for records came.
    requests: usize,
    /// The kinds of the iterators that were asked for.
    asked: Vec<String>,
}

type Shared = Arc<Mutex<Stream>>;

pub struct Kinesis {
    stream: Shared,
    address: String,
    server: Option<Runtime>,
}

impl Drop for Kinesis {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown_background();
        }
    }
}

/// The sequence number of the record `place` of the shard `name`.
pub fn number(name: &str, place: usize) -> String {
    let shard = name.trim_start_matches("shardId-");
    format!("495903382714902566085596925{shard}0000000000000{place:04}")
}

fn place(name: &str, number: &str) -> Result<usize, String> {
    let start = self::number(name, 0);
    let of_shard = number.starts_with(&start[..start.len() - 4]) && number.len() == start.len();
    let place = number
        .get(start.len() - 4..)
        .and_then(|place| place.parse().ok());
    place
        .filter(|_| of_shard)
        .ok_or_else(|| "InvalidArgumentException".to_owned())
}

pub fn name(number: usize) -> String {
    format!("shardId-{number:012}")
}

impl Kinesis {
    /// Starts one with the stream `s` of `shards` shards.
    pub async fn start(shards: usize) -> Self {
        let stream = Shared::default();
        {
            let mut stream = stream.lock().unwrap();
            stream.most = usize::MAX;
            stream.shards = (0..shards)
                .map(|number| Shard {
                    name: name(number),
                    ..Shard::default()
                })
                .collect();
        }
        let server = Runtime::new().unwrap();
        let app = Router::new()
            .fallback(answer)
            .with_state(Arc::clone(&stream));
        let listening = server.spawn(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app).await });
            address
        });
        Self {
            stream,
            address: listening.await.unwrap(),
            server: Some(server),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Stream> {
        self.stream.lock().unwrap()
    }

    /// The settings of an index that reads the stream.
    pub fn settings(&self) -> Value {
        json!({
            "index.ingestion_source.type": "kinesis",
            "index.ingestion_source.param.stream": "s",
            "index.ingestion_source.param.region": "eu-north-1",
            "index.ingestion_source.param.access_key": "AKIDEXAMPLE",
            "index.ingestion_source.param.secret_key": SECRET,
            "index.ingestion_source.param.endpoint_override": self.address,
        })
    }

    /// Sends `messages`, which came at the time `at`, to shard `shard`.
    pub fn send(&self, shard: usize, at: i64, messages: &[String]) {
        let mut stream = self.lock();
        let records = messages.iter().map(|message| (at, message.clone()));
        stream.shards[shard].records.extend(records);
    }

    /// Has an answer hold at most `records`.
    pub fn answers_with(&self, records: usize) {
        self.lock().most = records;
    }

    pub fn expire(&self) {
        self.lock().age += 1;
    }

    /// Refuses the next request for records with the error `name`.
    pub fn refuse(&self, name: &str) {
        self.lock().refusals.push_back(name.to_owned());
    }

    /// Is too busy for requests for records after the first `answered`.
    pub fn is_busy_after(&self, answered: usize) {
        self.lock().patience = Some(answered);
    }

    /// How many requests for records came until now.
    pub fn requests(&self) -> usize {
        self.lock().requests
    }

    /// Whether all of the refusals were sent.
    pub fn has_refused(&self) -> bool {
        self.lock().refusals.is_empty()
    }

    /// Splits or merges shard `shard` into one that is new.
    pub fn close(&self, shard: usize) {
        let mut stream = self.lock();
        stream.shards[shard].is_closed = true;
        let name = name(stream.shards.len());
        stream.shards.push(Shard {
            name,
            ..Shard::default()
        });
    }

    /// Forgets the first shard, whose records are too old.
    pub fn forget(&self) {
        self.lock().shards.remove(0);
    }

    /// The kinds of the iterators that were asked for until now.
    pub fn asked(&self) -> Vec<String> {
        self.lock().asked.clone()
    }
}

async fn answer(
    State(stream): State<Shared>,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    let target = headers["x-amz-target"].to_str().unwrap();
    let answer = if is_signed(&headers, &body) {
        let body: Value = serde_json::from_slice(&body).unwrap();
        let mut stream = stream.lock().unwrap();
        match target {
            "Kinesis_20131202.DescribeStream" => Ok(stream.describe(&body)),
            "Kinesis_20131202.GetShardIterator" => stream.iterator(&body),
            "Kinesis_20131202.GetRecords" => stream.records(&body),
            _ => Err("UnknownOperationException".to_owned()),
        }
    } else {
        Err("InvalidSignatureException".to_owned())
    };
    match answer {
        Ok(answer) => (StatusCode::OK, Json(answer)),
        Err(name) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"__type": name, "message": "refused"})),
        ),
    }
}

/// Whether the request is signed with [`SECRET`].
fn is_signed(headers: &HeaderMap, body: &[u8]) -> bool {
    let header = |name: &str| headers[name].to_str().unwrap().to_owned();
    let signed = [
        "content-type",
        "host",
        "x-amz-content-sha256",
        "x-amz-date",
        "x-amz-target",
    ];
    let signed = signed.map(|name| (name.to_owned(), header(name)));
    let expected = authorization_for(
        "kinesis",
        &Credentials {
            access_key: "AKIDEXAMPLE".to_owned(),
            secret_key: SECRET.to_owned(),
            session_token: None,
        },
        &Signed {
            method: "POST",
            path: "/",
            query: &[],
            headers: &signed,
            payload_hash: &sha256_hex(body),
            amz_date: &header("x-amz-date"),
            region: "eu-north-1",
        },
    );
    header("authorization") == expected
}

impl Stream {
    fn describe(&self, body: &Value) -> Value {
        let after = body["ExclusiveStartShardId"].as_str().unwrap_or_default();
        let mut shards: Vec<Value> = self
            .shards
            .iter()
            .filter(|shard| shard.name.as_str() > after)
            .map(|shard| json!({"ShardId": shard.name}))
            .collect();
        let has_more = shards.len() > PAGE;
        shards.truncate(PAGE);
        json!({"StreamDescription": {"Shards": shards, "HasMoreShards": has_more}})
    }

    /// An iterator says how old it is, which shard it reads, and from where.
    fn iterator(&mut self, body: &Value) -> Result<Value, String> {
        let name = body["ShardId"].as_str().unwrap();
        let kind = body["ShardIteratorType"].as_str().unwrap();
        self.asked.push(kind.to_owned());
        let shard = self.shards.iter().find(|shard| shard.name == name);
        let shard = shard.ok_or("ResourceNotFoundException")?;
        let given = body["StartingSequenceNumber"].as_str();
        let start = match kind {
            "TRIM_HORIZON" => 0,
            "AT_TIMESTAMP" => {
                let since = body["Timestamp"].as_f64().unwrap();
                let early = |(at, _): &&Record| {
                    std::time::Duration::from_millis(u64::try_from(*at).unwrap()).as_secs_f64()
                        < since
                };
                shard.records.iter().take_while(early).count()
            }
            "AT_SEQUENCE_NUMBER" => place(name, given.unwrap())?,
            "AFTER_SEQUENCE_NUMBER" => place(name, given.unwrap())? + 1,
            _ => return Err("ValidationException".to_owned()),
        };
        Ok(json!({"ShardIterator": format!("{}/{name}/{start}", self.age)}))
    }

    fn records(&mut self, body: &Value) -> Result<Value, String> {
        self.requests += 1;
        if self.patience.is_some_and(|most| self.requests > most) {
            return Err("ProvisionedThroughputExceededException".to_owned());
        }
        if let Some(name) = self.refusals.pop_front() {
            return Err(name);
        }
        let token = body["ShardIterator"].as_str().unwrap();
        let mut parts = token.split('/');
        if parts.next() != Some(&self.age.to_string()) {
            return Err("ExpiredIteratorException".to_owned());
        }
        let name = parts.next().unwrap();
        let start: usize = parts.next().unwrap().parse().unwrap();
        let shard = self.shards.iter().find(|shard| shard.name == name);
        let shard = shard.ok_or("ResourceNotFoundException")?;
        let limit = usize::try_from(body["Limit"].as_u64().unwrap()).unwrap();
        let most = self.most.min(limit);
        let records = shard.records.iter().enumerate().skip(start).take(most);
        let records: Vec<Value> = records
            .map(|(place, (at, message))| {
                let at = std::time::Duration::from_millis(u64::try_from(*at).unwrap());
                json!({
                    "SequenceNumber": number(name, place),
                    "ApproximateArrivalTimestamp": at.as_secs_f64(),
                    "Data": STANDARD.encode(message),
                    "PartitionKey": "k",
                })
            })
            .collect();
        let end = start + records.len();
        let left = shard.records.len() - end;
        let mut answer = json!({"Records": records, "MillisBehindLatest": left * 1000});
        if !shard.is_closed || left > 0 {
            answer["NextShardIterator"] = json!(format!("{}/{name}/{end}", self.age));
        }
        Ok(answer)
    }
}
