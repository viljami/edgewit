use rstest::rstest;
use serde_json::json;

use super::*;

const ATTRIBUTES: [(&str, &str); 8] = [
    ("zone", "a"),
    ("remote_store.segment.repository", "segs"),
    ("remote_store.translog.repository", "logs"),
    ("remote_store.state.repository", "segs"),
    ("remote_store.repository.segs.type", "s3"),
    ("remote_store.repository.segs.settings.bucket", "b"),
    ("remote_store.repository.segs.settings.base_path", "p"),
    ("remote_store.repository.logs.type", "fs"),
];

fn attributes(without: &str) -> BTreeMap<String, String> {
    let kept = ATTRIBUTES.into_iter().filter(|(name, _)| *name != without);
    kept.map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[test]
fn the_attributes_name_the_repositories() {
    let read = read(&attributes("")).unwrap().unwrap();
    assert_eq!(
        (&*read.indices.segments, &*read.indices.translog),
        ("segs", "logs")
    );
    assert_eq!(
        serde_json::to_value(&read.repositories).unwrap(),
        json!({
            "logs": {"type": "fs", "settings": {}},
            "segs": {"type": "s3", "settings": {"bucket": "b", "base_path": "p"}},
        })
    );
}

#[test]
fn other_attributes_ask_for_none() {
    let zone = BTreeMap::from([("zone".to_owned(), "a".to_owned())]);
    assert_eq!(read(&zone), Ok(None));
}

/// As a joining OpenSearch node without it is refused.
#[rstest]
#[case("remote_store.segment.repository")]
#[case("remote_store.translog.repository")]
#[case("remote_store.state.repository")]
#[case("remote_store.repository.logs.type")]
fn a_missing_attribute_is_named(#[case] name: &str) {
    let refused = read(&attributes(name)).unwrap_err();
    assert_eq!(
        refused,
        format!("the node doesn't have the node attribute [{name}]")
    );
}
