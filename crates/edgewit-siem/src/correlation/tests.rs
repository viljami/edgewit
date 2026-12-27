use rstest::rstest;
use serde_json::{Value, json};

use super::{Rule, index};
use crate::{Kind, Refusal};

fn query() -> Value {
    json!({"index": "dns", "category": "DNS", "query": "ip: 1.2.3.4", "field": "ip"})
}

#[test]
fn a_rule_is_kept_as_opensearch_shows_it() {
    let body = json!({
        "name": "Same address",
        "correlate": [query(), {"index": "net", "category": "network", "field": "src"}],
        "time_window": 60000,
        "unknown": 1,
    });
    let rule = Rule::parse(&body).expect("a rule");
    let shown = json!({
        "name": "Same address",
        "correlate": [
            {"index": "dns", "category": "dns", "query": "ip: 1.2.3.4", "field": "ip"},
            {"index": "net", "category": "network", "field": "src"},
        ],
        "time_window": 60000,
        "trigger": null,
    });
    assert_eq!(rule.source(), shown);
    assert_eq!(Rule::parse(&shown), Ok(rule));
}

#[test]
fn a_window_is_five_minutes_unless_said() {
    let rule = Rule::parse(&json!({"name": "a_b,c-d.e"})).expect("a rule");
    assert_eq!((rule.window, rule.queries), (300_000, Vec::new()));
}

#[rstest]
#[case::shortest(5, true)]
#[case::longest(50, true)]
#[case::too_short(4, false)]
#[case::too_long(51, false)]
fn a_name_has_a_length(#[case] length: usize, #[case] is_fine: bool) {
    let rule = Rule::parse(&json!({"name": "a".repeat(length)}));
    assert_eq!(rule.is_ok(), is_fine);
}

#[test]
fn a_rule_has_at_most_ten_queries() {
    let with = |count: usize| {
        let queries: Vec<Value> = std::iter::repeat_with(query).take(count).collect();
        Rule::parse(&json!({"name": "queries", "correlate": queries}))
    };
    assert_eq!(with(10).expect("a rule").queries.len(), 10);
    let reason = "Validation Failed: 1: a correlation rule has at most 10 queries;";
    assert_eq!(with(11), Err(Refusal::new(400, Kind::Validation, reason)));
}

const NAME: &str = "Validation Failed: 1: the name of a correlation rule has 5 to 50 letters, digits, spaces and [_,-.];";

#[rstest]
#[case::nothing(json!({}), Kind::Validation, NAME)]
#[case::signs(json!({"name": "what?!"}), Kind::Validation, NAME)]
#[case::no_object(json!([]), Kind::Argument, "[correlation rule] must be an object")]
#[case::window(json!({"time_window": "x"}), Kind::Argument, "For input string: \"x\"")]
#[case::trigger(
    json!({"trigger": {"name": "t"}}),
    Kind::Argument,
    "[trigger] is not supported by Edgewit: a correlation rule makes no alerts"
)]
#[case::queries(json!({"correlate": 3}), Kind::Argument, "[correlate] must be a list")]
#[case::a_query(json!({"correlate": [3]}), Kind::Argument, "[correlate] must be an object")]
#[case::no_index(
    json!({"correlate": [{"category": "dns", "field": "ip"}]}),
    Kind::Validation,
    "Validation Failed: 1: a query of a correlation rule has no [index];"
)]
#[case::no_type(
    json!({"correlate": [{"index": "dns", "field": "ip"}]}),
    Kind::Validation,
    "Validation Failed: 1: a query of a correlation rule has no [category];"
)]
#[case::asks_nothing(
    json!({"correlate": [{"index": "dns", "category": "dns", "query": "", "field": ""}]}),
    Kind::Validation,
    "Validation Failed: 1: a query of a correlation rule needs a [query] or a [field];"
)]
fn a_rule_that_cannot_be_used_is_refused(
    #[case] mut body: Value,
    #[case] kind: Kind,
    #[case] reason: &str,
) {
    if let Some(fields) = body.as_object_mut().filter(|fields| !fields.is_empty()) {
        fields.entry("name").or_insert_with(|| json!("a rule"));
    }
    assert_eq!(Rule::parse(&body), Err(Refusal::new(400, kind, reason)));
}

#[rstest]
#[case::by_query(
    json!({"index": "dns", "category": "dns", "query": "a: 1"}),
    json!([{"query_string": {"query": "a: 1"}}]),
    json!([])
)]
#[case::by_field(
    json!({"index": "dns", "category": "dns", "field": "ip"}),
    json!([{"exists": {"field": "ip"}}]),
    json!(["ip"])
)]
fn a_query_asks_for_documents(#[case] query: Value, #[case] asks: Value, #[case] fields: Value) {
    let rule = Rule::parse(&json!({"name": "queries", "correlate": [query]})).expect("a rule");
    let search = rule.queries[0].search(&["1", "2"]);
    let filter = &search["query"]["bool"]["filter"];
    assert_eq!(filter[0], json!({"ids": {"values": ["1", "2"]}}));
    assert_eq!(filter[1], asks[0]);
    assert_eq!(filter.as_array().map(Vec::len), Some(2));
    assert_eq!(
        (&search["fields"], &search["size"]),
        (&fields, &json!(1000))
    );
}

#[test]
fn pairs_have_an_index_with_the_fields_that_are_searched() {
    let index = index();
    for field in ["finding1", "finding2"] {
        assert_eq!(index["mappings"]["properties"][field]["type"], "keyword");
    }
    assert_eq!(index["mappings"]["properties"]["timestamp"]["type"], "date");
}
