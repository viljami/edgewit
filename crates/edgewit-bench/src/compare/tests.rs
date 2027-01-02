use super::*;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn flags_set_targets_and_limits() {
    let options = options(&args(
        "--data d.json --docs 1000 --clients 2 --edgewit http://e:1 --edgewit-container ew --opensearch-container os",
    ))
    .unwrap();
    assert_eq!(options.data, "d.json");
    assert_eq!(options.docs, Some(1000));
    assert_eq!(options.clients, 2);
    assert_eq!(options.targets[0].url(), "http://e:1");
    assert_eq!(options.targets[0].container.as_deref(), Some("ew"));
    assert_eq!(options.targets[1].container.as_deref(), Some("os"));
}

#[test]
fn a_server_can_be_left_out() {
    let options = options(&args(
        "--data d.json --opensearch none --quickwit none --elasticsearch none",
    ))
    .unwrap();
    assert_eq!(options.targets.len(), 1);
    assert_eq!(options.targets[0].name, "edgewit");
}

#[test]
fn bad_flags_are_refused() {
    assert!(options(&args("--docs 5")).is_err());
    assert!(options(&args("--data d --nope 1")).is_err());
    assert!(options(&args("--data d --bulk 0")).is_err());
    assert!(options(&args("--data")).is_err());
}

#[test]
fn summaries_show_totals_or_errors() {
    assert_eq!(
        summary(r#"{"hits":{"total":{"value":10000,"relation":"gte"}}}"#),
        "10000 gte"
    );
    assert_eq!(
        summary(r#"{"error":{"type":"parsing_exception"}}"#),
        "error parsing_exception"
    );
    assert_eq!(summary("nope"), "not JSON");
}

#[test]
fn load_flags_set_client_counts_and_duration() {
    let parsed = options(&args("--skip-ingest true --load 1,4,16 --load-seconds 5")).unwrap();
    assert_eq!(parsed.load, [1, 4, 16]);
    assert_eq!(parsed.load_time, Duration::from_secs(5));
    assert!(options(&args("--skip-ingest true --load 0,4")).is_err());
}

#[test]
fn quickwit_and_elasticsearch_are_targets_too() {
    let parsed = options(&args(
        "--data d.json --quickwit http://q:7280 --quickwit-container qw",
    ))
    .unwrap();
    assert_eq!(parsed.targets.len(), 4);
    assert_eq!(parsed.targets[3].name, "elasticsearch");
    assert_eq!(parsed.targets[2].url(), "http://q:7280");
    assert_eq!(parsed.targets[2].container.as_deref(), Some("qw"));
    let parsed = options(&args("--data d.json --quickwit none")).unwrap();
    assert_eq!(parsed.targets.len(), 3);
}

#[test]
fn a_cluster_is_a_list_of_nodes_with_shards_and_replicas() {
    let parsed = options(&args(
        "--data d.json --grow-to 5000 --shards 12 --replicas 1 --edgewit http://a:1,http://b:2",
    ))
    .unwrap();
    assert_eq!(parsed.targets[0].nodes, ["http://a:1", "http://b:2"]);
    assert_eq!(parsed.grow_to, Some(5000));
    assert_eq!((parsed.layout.shards, parsed.layout.replicas), (12, 1));
    assert!(options(&args("--data d.json --grow-to 0")).is_err());
    assert!(options(&args("--data d.json --shards 0")).is_err());
}

#[test]
fn the_store_size_counts_every_copy() {
    let stats = r#"{"_all":{"primaries":{"store":{"size_in_bytes":5}},"total":{"store":{"size_in_bytes":10}}}}"#;
    assert_eq!(store_size(stats), Some(10));
    assert_eq!(store_size("{}"), None);
}

#[test]
fn the_documents_are_a_corpus_or_generated_readings() {
    let parsed = options(&args("--readings 100")).unwrap();
    assert_eq!(parsed.readings, Some(100));
    assert_eq!(parsed.layout.kind, workload::Kind::Readings);
    assert!(options(&args("--readings 100 --data d.json")).is_err());
    assert!(options(&args("--load 1")).is_err());
    assert!(options(&args("--skip-ingest true")).is_ok());
}
