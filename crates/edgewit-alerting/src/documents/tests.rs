use rstest::rstest;

use super::*;

fn parse(input: &Value) -> Result<Documents, Refusal> {
    Documents::parse(input.as_object().unwrap(), &mut || "made".to_owned())
}

/// An input with one query, whose fields `more` replaces.
fn with_query(more: &Value) -> Value {
    let mut query = json!({"id": "q1", "name": "west", "query": "region:x", "tags": ["t"]});
    for (name, value) in more.as_object().unwrap() {
        query[name] = value.clone();
    }
    json!({"indices": ["logs"], "queries": [query]})
}

#[test]
fn an_input_is_shown_with_its_defaults() {
    let input = json!({"indices": ["logs"], "queries": [{"name": "west", "query": "region:x"}]});
    let expected = json!({"doc_level_input": {
        "description": "",
        "indices": ["logs"],
        "queries": [{
            "id": "made",
            "name": "west",
            "fields": [],
            "query": "region:x",
            "tags": [],
            "query_field_names": [],
        }],
        "fan_out_enabled": true,
    }});
    assert_eq!(parse(&input).unwrap().render(), expected);
}

#[test]
fn an_input_is_shown_as_it_was_given() {
    let input = json!({"doc_level_input": {
        "description": "d",
        "indices": ["logs", "more"],
        "queries": [{
            "id": "q1",
            "name": "we st",
            "fields": ["region"],
            "query": "x",
            "tags": ["a", ""],
            "query_field_names": ["region"],
        }],
        "fan_out_enabled": false,
    }});
    assert_eq!(parse(&input["doc_level_input"]).unwrap().render(), input);
}

#[rstest]
#[case::no_indices(json!({"queries": []}), "DocLevelMonitorInput has no indices")]
#[case::indices_no_list(json!({"indices": "logs"}), "[indices] must be a list")]
#[case::indices_no_texts(json!({"indices": [1]}), "[indices] must be a list of texts")]
#[case::no_name(with_query(&json!({"name": null})), "[name] is missing")]
#[case::empty_name(with_query(&json!({"name": ""})), "The query name, , should be between 1 - 256 characters.")]
#[case::no_query(with_query(&json!({"query": null})), "[query] is missing")]
#[case::empty_query(with_query(&json!({"query": " "})), "The query [west] is empty: it would find nothing")]
#[case::tag_with_space(
    with_query(&json!({"tags": ["ok", "a b"]})),
    "The query tag, a b, contains an invalid character: [' ','[',']','{','}','(',')']"
)]
fn a_bad_input_is_refused(#[case] input: Value, #[case] reason: &str) {
    assert_eq!(parse(&input).unwrap_err(), Refusal::bad(reason));
}

#[test]
fn a_name_has_at_most_256_characters_and_a_monitor_1000_queries() {
    let named = |length: usize| parse(&with_query(&json!({"name": "ä".repeat(length)})));
    assert!(named(256).is_ok());
    assert!(named(257).is_err());
    let query = json!({"name": "west", "query": "x"});
    let many =
        |count: usize| parse(&json!({"indices": ["logs"], "queries": vec![query.clone(); count]}));
    assert!(many(1000).is_ok());
    let reason = "A doc_level_monitor has at most 1000 queries in Edgewit";
    assert_eq!(many(1001).unwrap_err(), Refusal::bad(reason));
}

#[test]
fn one_search_asks_all_queries_and_hits_name_them_by_their_places() {
    let input = json!({"indices": ["logs"], "queries": [
        {"name": "west", "query": "region:west"},
        {"name": "eu", "query": "eu", "fields": ["region", "zone"]},
    ]});
    let expected = json!({"bool": {
        "should": [
            {"query_string": {"query": "region:west", "_name": "0"}},
            {"query_string": {"query": "eu", "_name": "1", "fields": ["region", "zone"]}},
        ],
        "minimum_should_match": 1,
    }});
    assert_eq!(parse(&input).unwrap().query(), expected);
}

#[test]
fn findings_and_positions_are_kept_in_hidden_indices() {
    let (findings, positions) = (finding::index(), position::index());
    for index in [&findings, &positions] {
        assert_eq!(index["settings"]["index"]["hidden"], true, "{index}");
    }
    let fields = &findings["mappings"]["properties"];
    assert_eq!(fields["related_doc_ids"]["type"], "keyword");
    assert_eq!(fields["timestamp"]["type"], "date");
}
