//! Reads one partition of a Kafka topic from the offset it is told to. It joins no consumer group and commits nothing: who
//! reads knows where it is.
//! <https://kafka.apache.org/protocol>

mod batches;
mod connection;
mod error;
mod pem;
mod scram;
mod security;
mod tls;

pub use batches::Record;
pub use error::Error;
pub use security::{Identity, Mechanism, Security, SignIn, Tls};

use std::time::Duration;

use bytes::Bytes;
use kafka_protocol::{
    messages::{
        BrokerId, FetchRequest, ListOffsetsRequest, MetadataRequest, MetadataResponse, TopicName,
        fetch_request::{FetchPartition, FetchTopic},
        list_offsets_request::{ListOffsetsPartition, ListOffsetsTopic},
        metadata_request::MetadataRequestTopic,
    },
    protocol::StrBytes,
};

use connection::{Connection, Connector};

/// The newest versions of the requests that name a topic by its name.
const METADATA: i16 = 9;
const LIST_OFFSETS: i16 = 7;
const FETCH: i16 = 12;

/// Who asks: a client and not a broker that copies the partition.
const CLIENT: BrokerId = BrokerId(-1);

/// How long a broker may take to answer, beside the time it is asked to wait.
const PATIENCE: Duration = Duration::from_secs(30);

/// The most bytes to fetch at once. A larger batch comes whole, on its own.
const FETCH_BYTES: i32 = 1 << 20;

/// The partition to read, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// Brokers to ask for the others, each `host:port`.
    pub servers: Vec<String>,
    pub topic: String,
    pub partition: i32,
    /// How the reader names itself to the brokers.
    pub client_id: String,
    pub security: Security,
    /// Whether it leaves out the messages of transactions that were given up, and waits for those that still run.
    pub only_committed: bool,
}

/// Where in a partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// The oldest message that is there.
    Earliest,
    /// The next message to come.
    Latest,
    /// The first message at or after this time, in milliseconds since 1970.
    Time(i64),
}

/// What a partition had from an offset on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub records: Vec<Record>,
    /// The offset to ask for next. It may pass the last record: a partition also holds what is no message.
    pub next: i64,
    /// The offset after the last message that a reader gets of the partition now.
    pub end: i64,
}

/// Reads a partition from the broker that leads it. After an [`Error::Failed`], connect again: another may lead now.
#[derive(Debug)]
pub struct Consumer {
    topic: TopicName,
    partition: i32,
    leader: Connection,
    only_committed: bool,
}

impl Consumer {
    /// Finds the broker that leads the partition, and connects to it.
    ///
    /// # Errors
    ///
    /// No server answers, or the topic, the partition or its leader is not there.
    pub async fn connect(source: &Source) -> Result<Self, Error> {
        let connector = Connector::new(&source.client_id, &source.security)?;
        let mut failed = Error::failed("no bootstrap server is given");
        for server in &source.servers {
            match Self::through(server, source, &connector).await {
                Ok(consumer) => return Ok(consumer),
                Err(error) => failed = error,
            }
        }
        Err(failed)
    }

    /// Connects to the leader that `server` names.
    async fn through(
        server: &str,
        source: &Source,
        connector: &Connector<'_>,
    ) -> Result<Self, Error> {
        let (host, port) = address(server)?;
        let topic = TopicName(StrBytes::from_string(source.topic.clone()));
        let mut broker = connector.open(host, port).await?;
        let asked = MetadataRequestTopic::default().with_name(Some(topic.clone()));
        let request = MetadataRequest::default()
            .with_topics(Some(vec![asked]))
            .with_allow_auto_topic_creation(false);
        let answer = broker.ask(&request, METADATA, PATIENCE).await?;
        let (host, port) = leader(&answer, source)?;
        Ok(Self {
            topic,
            partition: source.partition,
            leader: connector.open(&host, port).await?,
            only_committed: source.only_committed,
        })
    }

    /// The offset of the message `at`. For a time after that of the last message, the offset of the next one.
    ///
    /// # Errors
    ///
    /// The broker does not answer, or refuses.
    pub async fn offset(&mut self, at: At) -> Result<i64, Error> {
        let timestamp = match at {
            At::Latest => -1,
            At::Earliest => -2,
            At::Time(millis) => millis.max(0),
        };
        let partition = ListOffsetsPartition::default()
            .with_partition_index(self.partition)
            .with_timestamp(timestamp);
        let topic = ListOffsetsTopic::default()
            .with_name(self.topic.clone())
            .with_partitions(vec![partition]);
        let request = ListOffsetsRequest::default()
            .with_replica_id(CLIENT)
            .with_isolation_level(self.only_committed.into())
            .with_topics(vec![topic]);
        let answer = self.leader.ask(&request, LIST_OFFSETS, PATIENCE).await?;
        let mut partitions = answer.topics.into_iter().flat_map(|topic| topic.partitions);
        let found = partitions.next().ok_or_else(Error::unanswered)?;
        Error::check(found.error_code)?;
        if found.offset < 0 && matches!(at, At::Time(_)) {
            return Box::pin(self.offset(At::Latest)).await;
        }
        Ok(found.offset)
    }

    /// The messages from `offset` on: what is there, or what comes within `wait`.
    ///
    /// # Errors
    ///
    /// [`Error::OutOfRange`] when the partition does not have `offset`, and [`Error::Failed`] when the broker does not
    /// answer or its answer cannot be read.
    pub async fn fetch(&mut self, offset: i64, wait: Duration) -> Result<Fetched, Error> {
        let partition = FetchPartition::default()
            .with_partition(self.partition)
            .with_fetch_offset(offset)
            .with_partition_max_bytes(FETCH_BYTES);
        let topic = FetchTopic::default()
            .with_topic(self.topic.clone())
            .with_partitions(vec![partition]);
        let request = FetchRequest::default()
            .with_replica_id(CLIENT)
            .with_max_wait_ms(i32::try_from(wait.as_millis()).unwrap_or(i32::MAX))
            .with_min_bytes(1)
            .with_max_bytes(FETCH_BYTES)
            .with_isolation_level(self.only_committed.into())
            .with_topics(vec![topic]);
        let answer = self.leader.ask(&request, FETCH, PATIENCE + wait).await?;
        Error::check(answer.error_code)?;
        let mut partitions = answer
            .responses
            .into_iter()
            .flat_map(|topic| topic.partitions);
        let found = partitions.next().ok_or_else(Error::unanswered)?;
        Error::check(found.error_code)?;
        let aborted = found.aborted_transactions.unwrap_or_default();
        let records = found.records.unwrap_or_else(Bytes::new);
        let (records, next) = batches::read(records, offset, aborted)?;
        Ok(Fetched {
            records,
            next,
            end: if self.only_committed {
                found.last_stable_offset
            } else {
                found.high_watermark
            },
        })
    }
}

/// The host and the port of `server`, whose host may be an IPv6 address in brackets.
fn address(server: &str) -> Result<(&str, u16), Error> {
    let split = server.rsplit_once(':');
    let read = split.and_then(|(host, port)| Some((host, port.parse().ok()?)));
    let (host, port) =
        read.ok_or_else(|| Error::failed(format!("invalid bootstrap server [{server}]")))?;
    Ok((host.trim_start_matches('[').trim_end_matches(']'), port))
}

/// Where the broker is that leads the partition of `source`.
fn leader(answer: &MetadataResponse, source: &Source) -> Result<(String, u16), Error> {
    let topic = answer.topics.first().ok_or_else(Error::unanswered)?;
    Error::check(topic.error_code)?;
    let mut partitions = topic.partitions.iter();
    let partition = partitions
        .find(|partition| partition.partition_index == source.partition)
        .ok_or_else(|| {
            let Source {
                topic, partition, ..
            } = source;
            Error::failed(format!(
                "topic [{topic}] does not have partition [{partition}]"
            ))
        })?;
    let mut brokers = answer.brokers.iter();
    let broker = brokers.find(|broker| broker.node_id == partition.leader_id);
    let place = broker.and_then(|broker| {
        let port = u16::try_from(broker.port).ok()?;
        Some((broker.host.to_string(), port))
    });
    place.ok_or_else(|| Error::failed("no broker leads the partition now"))
}

#[cfg(test)]
mod tests;
