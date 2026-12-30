//! What the broker answers.

use std::{
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use bytes::{Bytes, BytesMut};
use kafka_protocol::{
    ResponseError,
    messages::{
        ApiVersionsRequest, ApiVersionsResponse, BrokerId, FetchRequest, FetchResponse,
        ListOffsetsRequest, ListOffsetsResponse, MetadataRequest, MetadataResponse, ProducerId,
        ResponseHeader, SaslAuthenticateRequest, SaslHandshakeRequest,
        api_versions_response::ApiVersion,
        fetch_response::{AbortedTransaction, FetchableTopicResponse, PartitionData},
        list_offsets_response::{ListOffsetsPartitionResponse, ListOffsetsTopicResponse},
        metadata_response::{
            MetadataResponseBroker, MetadataResponsePartition, MetadataResponseTopic,
        },
    },
    protocol::{Encodable, HeaderVersion, Request, decode_request_header_from_buffer},
};

use crate::{State, lock, sign_in::SignIn};

/// The broker's own id.
const ID: BrokerId = BrokerId(1);

/// The answer to the frame `request` of the broker at `port`, as a frame. `None` for a client that did not `sign_in` first.
pub fn answer(
    mut request: Bytes,
    port: u16,
    state: &Mutex<State>,
    sign_in: &mut Option<SignIn>,
) -> Option<Bytes> {
    let header = decode_request_header_from_buffer(&mut request).expect("a request header");
    let version = header.request_api_version;
    if let Some(client) = &header.client_id {
        let clients = &mut lock(state).clients;
        if !clients.iter().any(|known| **known == **client) {
            clients.push(client.to_string());
        }
    }
    let mut frame = BytesMut::new();
    let answered = ResponseHeader::default().with_correlation_id(header.correlation_id);
    match header.request_api_key {
        ApiVersionsRequest::KEY => {
            put::<ApiVersionsRequest>(&mut frame, &answered, version, &versions());
        }
        SaslHandshakeRequest::KEY => {
            let asked = read::<SaslHandshakeRequest>(request, version);
            let answer = sign_in.as_mut()?.begin(&asked.mechanism);
            put::<SaslHandshakeRequest>(&mut frame, &answered, version, &answer);
        }
        SaslAuthenticateRequest::KEY => {
            let asked = read::<SaslAuthenticateRequest>(request, version);
            let answer = sign_in.as_mut()?.hears(&asked.auth_bytes);
            put::<SaslAuthenticateRequest>(&mut frame, &answered, version, &answer);
        }
        _ if sign_in.as_ref().is_some_and(|sign_in| !sign_in.is_done()) => return None,
        MetadataRequest::KEY => {
            let asked = read::<MetadataRequest>(request, version);
            let answer = metadata(&asked, port, &lock(state));
            put::<MetadataRequest>(&mut frame, &answered, version, &answer);
        }
        ListOffsetsRequest::KEY => {
            let asked = read::<ListOffsetsRequest>(request, version);
            let answer = offsets(&asked, &lock(state));
            put::<ListOffsetsRequest>(&mut frame, &answered, version, &answer);
        }
        FetchRequest::KEY => {
            let asked = read::<FetchRequest>(request, version);
            put::<FetchRequest>(&mut frame, &answered, version, &fetched(&asked, state));
        }
        other => panic!("the broker does not know request {other}"),
    }
    Some(frame.freeze())
}

fn read<R: Request>(mut request: Bytes, version: i16) -> R {
    R::decode(&mut request, version).expect("a request")
}

fn put<R: Request>(
    frame: &mut BytesMut,
    header: &ResponseHeader,
    version: i16,
    answer: &R::Response,
) {
    let kind = R::Response::header_version(version);
    header.encode(frame, kind).expect("an answer header");
    answer.encode(frame, version).expect("an answer");
}

fn versions() -> ApiVersionsResponse {
    /// The first version is all that clients ask of this one.
    fn first<R: Request>() -> ApiVersion {
        ApiVersion::default().with_api_key(R::KEY)
    }
    fn of<R: Request>() -> ApiVersion {
        ApiVersion::default()
            .with_api_key(R::KEY)
            .with_min_version(R::VERSIONS.min)
            .with_max_version(R::VERSIONS.max)
    }
    ApiVersionsResponse::default().with_api_keys(vec![
        first::<ApiVersionsRequest>(),
        of::<MetadataRequest>(),
        of::<ListOffsetsRequest>(),
        of::<FetchRequest>(),
        of::<SaslHandshakeRequest>(),
        of::<SaslAuthenticateRequest>(),
    ])
}

fn metadata(asked: &MetadataRequest, port: u16, state: &State) -> MetadataResponse {
    let names = asked
        .topics
        .iter()
        .flatten()
        .filter_map(|topic| topic.name.clone());
    let topics = names.map(|name| {
        let logs = state.topics.get(name.as_str());
        let count = logs.map_or(0, Vec::len);
        let unknown = ResponseError::UnknownTopicOrPartition.code();
        let partitions = (0..).take(count).map(|partition| {
            MetadataResponsePartition::default()
                .with_partition_index(partition)
                .with_leader_id(ID)
        });
        MetadataResponseTopic::default()
            .with_name(Some(name))
            .with_error_code(if logs.is_some() { 0 } else { unknown })
            .with_partitions(partitions.collect())
    });
    let broker = MetadataResponseBroker::default()
        .with_node_id(ID)
        .with_host("127.0.0.1".into())
        .with_port(port.into());
    MetadataResponse::default()
        .with_topics(topics.collect())
        .with_brokers(vec![broker])
}

fn offsets(asked: &ListOffsetsRequest, state: &State) -> ListOffsetsResponse {
    check(asked.replica_id);
    let asked_level = asked.isolation_level;
    let topics = asked.topics.iter().map(|topic| {
        let logs = &state.topics[topic.name.as_str()];
        let partitions = topic.partitions.iter().map(|asked| {
            let log = &logs[place(asked.partition_index)];
            let offset = match asked.timestamp {
                -1 if asked_for_committed(asked_level) => log.stable(),
                -1 => log.next(),
                -2 => log.first(),
                time => log.at(time).unwrap_or(-1),
            };
            ListOffsetsPartitionResponse::default()
                .with_partition_index(asked.partition_index)
                .with_offset(offset)
        });
        ListOffsetsTopicResponse::default()
            .with_name(topic.name.clone())
            .with_partitions(partitions.collect())
    });
    ListOffsetsResponse::default().with_topics(topics.collect())
}

/// Waits for messages as long as it is asked to.
fn fetched(asked: &FetchRequest, state: &Mutex<State>) -> FetchResponse {
    check(asked.replica_id);
    let wait = u64::try_from(asked.max_wait_ms).unwrap_or_default();
    let until = Instant::now() + Duration::from_millis(wait);
    let [topic] = &*asked.topics else {
        panic!("the broker answers for one topic at a time");
    };
    let [partition] = &*topic.partitions else {
        panic!("the broker answers for one partition at a time");
    };
    let most = asked.max_bytes.min(partition.partition_max_bytes);
    let most = usize::try_from(most).unwrap_or_default();
    loop {
        let state = lock(state);
        let log = &state.topics[topic.topic.as_str()][place(partition.partition)];
        let is_known = (log.first()..=log.next()).contains(&partition.fetch_offset);
        let only_committed = asked_for_committed(asked.isolation_level);
        let (end, stable) = (log.next(), log.stable());
        let upto = if only_committed { stable } else { end };
        let records = log.from(partition.fetch_offset, upto, most);
        let given_up = log
            .given_up(partition.fetch_offset)
            .map(|(producer, first)| {
                AbortedTransaction::default()
                    .with_producer_id(ProducerId(producer))
                    .with_first_offset(first)
            });
        let given_up = only_committed.then(|| given_up.collect());
        let is_over = state.is_stopped || state.is_silent || Instant::now() >= until;
        drop(state);
        if is_known && records.is_empty() && !is_over {
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        let out_of_range = ResponseError::OffsetOutOfRange.code();
        let found = PartitionData::default()
            .with_partition_index(partition.partition)
            .with_error_code(if is_known { 0 } else { out_of_range })
            .with_high_watermark(if is_known { end } else { -1 })
            .with_last_stable_offset(if is_known { stable } else { -1 })
            .with_aborted_transactions(given_up)
            .with_records(is_known.then_some(records));
        let topic = FetchableTopicResponse::default()
            .with_topic(topic.topic.clone())
            .with_partitions(vec![found]);
        return FetchResponse::default().with_responses(vec![topic]);
    }
}

/// Refuses one that says it is a broker, which would get what clients may not see yet.
fn check(replica: BrokerId) {
    assert_eq!(*replica, -1, "only clients read here");
}

/// Whether a client with this isolation level wants only what is committed.
fn asked_for_committed(level: i8) -> bool {
    level == 1
}

fn place(partition: i32) -> usize {
    usize::try_from(partition).expect("a partition")
}
