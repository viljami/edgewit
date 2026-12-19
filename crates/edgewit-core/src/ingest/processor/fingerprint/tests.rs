//! `fingerprint`, with hashes OpenSearch 3.10.1 computed.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case(json!({"fields": ["a", "b"]}), json!({"a": "x", "b": {"c": [1, 2.5, true, null]}}),
    Ok("SHA-1@2.16.0:7z9bgdSKXpzZTTOSlX28mynz6jE="))]
#[case(json!({"exclude_fields": ["a"]}), json!({"a": "x", "b": "y", "c": {"d": 1}}), Ok("SHA-1@2.16.0:jmK6XVck7LNESHjiNakcrosxchk="))]
#[case(json!({"fields": ["a", "a", "_id"]}), json!({"a": "x"}), Ok("SHA-1@2.16.0:y3GvwVv1aS25FAGBVVaDm1Ve4yI="))]
#[case(json!({}), json!({"a": "x"}), Ok("SHA-1@2.16.0:y3GvwVv1aS25FAGBVVaDm1Ve4yI="))]
#[case(json!({"fields": ["a", "q"], "ignore_missing": true}), json!({"a": "x"}), Ok("SHA-1@2.16.0:y3GvwVv1aS25FAGBVVaDm1Ve4yI="))]
#[case(json!({"fields": ["b"]}), json!({"a": "", "b": null}), Ok("SHA-1@2.16.0:0NIf0l99UEgUSoLdrwHTqh4rp38="))]
#[case(json!({"fields": ["a"]}), json!({"a": {"x": {}, "y": {"z": [{"q": 1, "p": 2}]}, "w": "é"}}),
    Ok("SHA-1@2.16.0:o+04Bn+g+HyiJhwrhye1UiTPLA4="))]
#[case(json!({"fields": ["a"], "hash_method": "MD5@2.16.0"}), json!({"a": "x"}), Ok("MD5@2.16.0:dEdjh8U8mlB4+AOL9u+FQg=="))]
#[case(json!({"fields": ["a"], "hash_method": "SHA-256@2.16.0"}), json!({"a": "x"}),
    Ok("SHA-256@2.16.0:+Evi39sey8YcMKdQ8b80bge/B/neFvLerpGgRzuxtoE="))]
#[case(json!({"fields": ["a"], "hash_method": "SHA3-256@2.16.0"}), json!({"a": "x"}),
    Ok("SHA3-256@2.16.0:2do5T924cvDmILko4pKsDPzmkxbMZJ44TFkJFUmMNh8="))]
#[case(json!({"fields": ["a", "q"]}), json!({"a": "x"}), Err("field [q] doesn't exist"))]
fn fingerprints_match_opensearch(
    #[case] options: Value,
    #[case] source: Value,
    #[case] expected: Result<&str, &str>,
) {
    let out = run(&json!({"fingerprint": options}), &source)
        .map(|out| out["fingerprint"].as_str().unwrap_or_default().to_owned());
    assert_eq!(out, expected.map(str::to_owned).map_err(str::to_owned));
}

#[test]
fn nothing_to_hash_writes_nothing() {
    let out = run(
        &json!({"fingerprint": {"exclude_fields": ["a"]}}),
        &json!({"a": "x"}),
    );
    assert_eq!(out, Ok(json!({"a": "x"})));
}

#[rstest]
#[case(json!({"fields": ["a"], "exclude_fields": ["b"]}), "[fields] either fields or exclude_fields can be set")]
#[case(json!({"fields": ["a"], "hash_method": "SHA-512"}),
    "[hash_method] hash method must be MD5@2.16.0, SHA-1@2.16.0, SHA-256@2.16.0 or SHA3-256@2.16.0")]
fn fingerprint_refuses_bad_options(#[case] options: Value, #[case] reason: &str) {
    assert_eq!(refusal(&json!({"fingerprint": options})), reason);
}
