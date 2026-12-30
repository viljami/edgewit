//! The stream that a shard reads, whichever service has it.

use std::time::Duration;

use axum::body::Bytes;
use edgewit_core::{
    ingestion::Next,
    settings::ingestion::{Ingestion, Start, secure::Secure},
};
use edgewit_kafka::{At, Error, Identity, Mechanism, Security, SignIn, Tls};
use edgewit_objectstore::s3::Credentials;

use super::{kinesis, status::End};
use crate::security::audit::now_millis;

/// One message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Record {
    /// Its offset or sequence number.
    pub number: String,
    /// What comes after it.
    pub next: Next,
    /// In milliseconds since 1970.
    pub timestamp: i64,
    pub value: Option<Bytes>,
}

impl From<edgewit_kafka::Record> for Record {
    fn from(record: edgewit_kafka::Record) -> Self {
        Self {
            number: record.offset.to_string(),
            next: Next::Offset(record.offset + 1),
            timestamp: record.timestamp,
            value: record.value,
        }
    }
}

impl From<kinesis::Record> for Record {
    fn from(record: kinesis::Record) -> Self {
        Self {
            next: Next::After(record.number.clone()),
            number: record.number,
            timestamp: record.timestamp,
            value: Some(record.data),
        }
    }
}

/// What a partition had from a place on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Fetched {
    pub records: Vec<Record>,
    /// What to ask for next. It may be past the last record: a partition also holds what is no message.
    pub next: Next,
    pub end: End,
}

/// Reads a partition.
#[derive(Debug)]
pub(super) enum Consumer {
    Kafka(Box<edgewit_kafka::Consumer>),
    Kinesis(Box<kinesis::Consumer>),
}

impl Consumer {
    /// Finds partition `number` of the stream that `ingestion` names, or the one with the name `part`. `client` names the
    /// reader to a broker.
    ///
    /// # Errors
    ///
    /// The settings lack something, or the partition is not found.
    pub(super) async fn connect(
        ingestion: &Ingestion,
        number: u32,
        part: Option<&str>,
        client: String,
    ) -> Result<Self, Error> {
        if ingestion.is_kinesis() {
            let source = stream(ingestion).map_err(Error::Failed)?;
            let consumer = kinesis::Consumer::connect(source, number, part).await?;
            return Ok(Self::Kinesis(Box::new(consumer)));
        }
        let source = topic(ingestion, number, client).map_err(Error::Failed)?;
        let consumer = edgewit_kafka::Consumer::connect(&source).await?;
        Ok(Self::Kafka(Box::new(consumer)))
    }

    /// The name of the partition, if it has one.
    pub(super) fn part(&self) -> Option<&str> {
        match self {
            Self::Kafka(_) => None,
            Self::Kinesis(consumer) => Some(consumer.shard()),
        }
    }

    /// Where `start` is.
    ///
    /// # Errors
    ///
    /// The broker does not say.
    pub(super) async fn find(&mut self, start: Start) -> Result<Next, Error> {
        let consumer = match self {
            Self::Kafka(consumer) => consumer,
            Self::Kinesis(_) => {
                let now = now_millis();
                return Ok(match start {
                    Start::Earliest => Next::Oldest,
                    // By the time, so that it is the same place after a restart, also when no record came meanwhile.
                    Start::Latest => Next::Since(now),
                    // Kinesis refuses a time to come.
                    Start::Time(millis) => Next::Since(millis.min(now)),
                    Start::Offset(number) => Next::At(number),
                });
            }
        };
        let at = match start {
            Start::Earliest => At::Earliest,
            Start::Latest => At::Latest,
            Start::Time(millis) => At::Time(millis),
            Start::Offset(offset) => {
                let offset = offset.parse();
                let wrong = |_| Error::Failed("the offset to start at is no number".to_owned());
                return offset.map(Next::Offset).map_err(wrong);
            }
        };
        consumer.offset(at).await.map(Next::Offset)
    }

    /// The messages from `next` on: what is there, or what comes within `wait`.
    ///
    /// # Errors
    ///
    /// [`Error::OutOfRange`] when a topic does not have `next`, and [`Error::Failed`] when there is no answer or it cannot be
    /// read.
    pub(super) async fn fetch(&mut self, next: &Next, wait: Duration) -> Result<Fetched, Error> {
        match (self, next) {
            (Self::Kafka(consumer), Next::Offset(offset)) => {
                let fetched = consumer.fetch(*offset, wait).await?;
                Ok(Fetched {
                    records: fetched.records.into_iter().map(Record::from).collect(),
                    next: Next::Offset(fetched.next),
                    end: End::Offset(fetched.end),
                })
            }
            // The index read Kinesis before.
            (Self::Kafka(_), _) => Err(Error::OutOfRange),
            (Self::Kinesis(consumer), _) => {
                let fetched = consumer.fetch(next, wait).await?;
                let records: Vec<Record> = fetched.records.into_iter().map(Record::from).collect();
                let last = records.last().map(|record| record.next.clone());
                Ok(Fetched {
                    records,
                    next: last.unwrap_or_else(|| next.clone()),
                    end: End::Unknown {
                        is_behind: fetched.is_behind,
                    },
                })
            }
        }
    }
}

/// The partition `number` of the topic that `ingestion` names.
fn topic(
    ingestion: &Ingestion,
    number: u32,
    client: String,
) -> Result<edgewit_kafka::Source, String> {
    let servers = ingestion.param("bootstrap_servers").unwrap_or_default();
    let servers = servers.split(',').map(str::trim);
    Ok(edgewit_kafka::Source {
        servers: servers
            .filter(|server| !server.is_empty())
            .map(str::to_owned)
            .collect(),
        topic: ingestion.param("topic").unwrap_or_default().to_owned(),
        partition: i32::try_from(number).unwrap_or(i32::MAX),
        client_id: client,
        security: security(ingestion.secure()?),
        only_committed: ingestion.only_committed(),
    })
}

/// How to connect, as the index says it.
fn security(secure: Secure<'_>) -> Security {
    let tls = secure.tls.map(|tls| Tls {
        trusted: tls.trusted.map(str::to_owned),
        own: tls.own.map(|(chain, key)| Identity {
            chain: chain.to_owned(),
            key: key.to_owned(),
        }),
    });
    let sign_in = secure.sign_in.map(|sign_in| SignIn {
        mechanism: match sign_in.mechanism {
            "SCRAM-SHA-256" => Mechanism::ScramSha256,
            "SCRAM-SHA-512" => Mechanism::ScramSha512,
            _ => Mechanism::Plain,
        },
        user: sign_in.user,
        password: sign_in.password,
    });
    Security { tls, sign_in }
}

/// The Kinesis stream that `ingestion` names.
fn stream(ingestion: &Ingestion) -> Result<kinesis::Source, String> {
    let needed = |name| {
        let given = ingestion.param(name).map(str::to_owned);
        given.ok_or_else(|| format!("[{name}] required property is missing"))
    };
    let endpoint = ingestion.param("endpoint_override").unwrap_or_default();
    Ok(kinesis::Source {
        region: needed("region")?,
        stream: needed("stream")?,
        credentials: Credentials {
            access_key: needed("access_key")?,
            secret_key: needed("secret_key")?,
            session_token: None,
        },
        endpoint: Some(endpoint.to_owned()).filter(|endpoint| !endpoint.is_empty()),
    })
}

#[cfg(test)]
mod tests;
