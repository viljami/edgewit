//! Which requests an allowlist lets through. The cases are what OpenSearch 3.10.1 answers.

use rstest::rstest;
use serde_json::json;

use super::{Allowlist, from_value, parse};

fn list(enabled: bool) -> Allowlist {
    let requests = json!({"/_cat/nodes": ["GET"], "/_cat/indices/": ["GET", "HEAD"], "/none": []});
    from_value(json!({"enabled": enabled, "requests": requests})).expect("an allowlist")
}

#[rstest]
#[case::named("GET", "/_cat/nodes", true)]
#[case::with_a_slash("GET", "/_cat/nodes/", true)]
#[case::named_with_a_slash("GET", "/_cat/indices/", true)]
#[case::without_its_slash("HEAD", "/_cat/indices", true)]
#[case::another_method("POST", "/_cat/nodes", false)]
#[case::a_method_in_small_letters("get", "/_cat/nodes", false)]
#[case::no_methods("GET", "/none", false)]
#[case::below("GET", "/_cat/nodes/x", false)]
#[case::above("GET", "/_cat", false)]
#[case::root("GET", "/", false)]
fn only_what_is_named_is_allowed(#[case] method: &str, #[case] path: &str, #[case] allowed: bool) {
    assert_eq!(list(true).allows(method, path), allowed);
    assert!(list(false).allows(method, path));
}

#[test]
fn the_root_can_be_named() {
    let list = from_value(json!({"enabled": true, "requests": {"/": ["GET"]}})).expect("a list");
    assert!(list.allows("GET", "/"));
}

#[test]
fn every_method_goes_by_its_name() {
    let names = [
        "CONNECT", "DELETE", "GET", "HEAD", "OPTIONS", "PATCH", "POST", "PUT", "TRACE",
    ];
    for name in names {
        let list = json!({"enabled": true, "requests": {"/a": [name]}});
        let list = from_value(list).expect("a list");
        let allowed: Vec<&str> = names.into_iter().filter(|m| list.allows(m, "/a")).collect();
        assert_eq!(allowed, [name]);
    }
}

#[test]
fn the_shipped_one_is_off() {
    let shipped = Allowlist::shipped();
    let shown = serde_json::to_value(&shipped).expect("json");
    let requests = json!({"/_cluster/settings": ["GET"], "/_cat/nodes": ["GET"]});
    assert_eq!(shown, json!({"enabled": false, "requests": requests}));
}

const META: &str = "_meta:\n  type: allowlist\n  config_version: 2\n";

#[test]
fn a_file_is_read() {
    let text =
        format!("{META}config:\n  enabled: true\n  requests:\n    /_cat/nodes:\n      - GET\n");
    let read = parse(&text).expect("a list");
    assert!(read.allows("GET", "/_cat/nodes"));
    assert!(!read.allows("GET", "/_cat/indices"));
    assert_eq!(parse(META).expect("no config"), Allowlist::default());
}

#[rstest]
#[case::no_meta("config:\n  enabled: true\n", "allowlist.yml has no _meta")]
#[case::a_method(&format!("{META}config:\n  requests:\n    /a: [FETCH]\n"), "allowlist.yml: config: unknown variant `FETCH`")]
#[case::a_field(&format!("{META}config:\n  on: true\n"), "allowlist.yml: config: unknown field `on`")]
#[case::a_section(&format!("{META}more: 1\n"), "allowlist.yml: unknown field [more], expected _meta and config")]
#[case::not_yaml("a: [", "allowlist.yml is not valid YAML")]
fn a_wrong_file_is_refused(#[case] text: &str, #[case] why: &str) {
    let refused = parse(text).expect_err("refused").to_string();
    assert!(refused.starts_with(why), "{refused}");
}
