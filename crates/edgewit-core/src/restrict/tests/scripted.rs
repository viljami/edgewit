//! Scripts in searches of users whose roles hide documents or fields (ADR 0488).

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Mask, Masked, People, Restriction, hidden_ssn, ids, owner, people};
use crate::{error::IndexError, json_tree, mapping::Mappings, search::query};

/// Fails on the document of `spock` alone.
const FAILS_ON_SPOCK: &str =
    "if (doc['owner'].value == 'spock') { throw new Exception('seen') } return ";

fn only_kirk() -> Restriction {
    Restriction::new(vec![owner("kirk")], &[])
}

/// Masks `ssn`.
#[derive(Debug)]
struct Stars;

impl Mask for Stars {
    fn masks(&self, path: &str) -> bool {
        path == "ssn"
    }

    fn masks_in(&self, _: &str) -> bool {
        false
    }

    fn mask(&self, path: &str, _: &str) -> Option<String> {
        self.masks(path).then(|| "***".to_owned())
    }
}

fn parsed(query: &Value) -> query::Query {
    query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap()
}

/// The first cause of `error`.
fn root(error: &IndexError) -> String {
    let mut error = error.clone();
    while let Some(cause) = error.detail.as_ref().and_then(|detail| {
        let cause = detail.caused_by.clone();
        cause.or_else(|| detail.cause.clone())
    }) {
        error = cause;
    }
    error.reason
}

fn scripted(result: &str) -> String {
    format!("{FAILS_ON_SPOCK}{result}")
}

/// A `should` clause, a score of a window of documents and a filter aggregation all look at documents before the role's
/// query has left them out.
#[rstest]
#[case::filter(json!({"query": {"script": {"script": scripted("true")}}}))]
#[case::should(json!({"query": {"bool": {"should": [
    {"script": {"script": scripted("true")}}, {"match_all": {}}
]}}}))]
#[case::must_not(json!({"query": {"bool": {"must_not": {"script": {"script": scripted("false")}}}}}))]
#[case::score(json!({"query": {"script_score": {
    "query": {"match_all": {}}, "script": {"source": scripted("2.0")}
}}}))]
#[case::function(json!({"query": {"bool": {"should": [
    {"function_score": {"script_score": {"script": {"source": scripted("2.0")}}}},
    {"term": {"owner": "kirk"}}
]}}}))]
#[case::terms_set(json!({"query": {"bool": {"should": [
    {"terms_set": {"owner": {
        "terms": ["kirk", "spock"], "minimum_should_match_script": {"source": scripted("1")}
    }}},
    {"match_all": {}}
]}}}))]
#[case::sort(json!({"sort": {"_script": {"type": "number", "script": scripted("1")}}}))]
#[case::field(json!({"script_fields": {"a": {"script": scripted("1")}}}))]
#[case::aggregation(json!({"aggs": {"a": {"filter": {"script": {"script": scripted("true")}}}}}))]
#[case::derived(json!({
    "derived": {"a": {"type": "keyword", "script": format!("{FAILS_ON_SPOCK}; emit('x')").replace("return ;", "")}},
    "query": {"bool": {"should": [{"term": {"a": "x"}}, {"match_all": {}}]}},
}))]
fn a_script_never_runs_on_a_hidden_document(people: People, #[case] body: Value) {
    let everybody = people.try_search_in("people", &body, Restriction::default());
    let restricted = people.search(&body, only_kirk());

    assert_eq!(root(&everybody.unwrap_err()), "seen");
    assert_eq!(ids(&restricted), ["1", "3"]);
}

#[rstest]
fn the_role_may_have_a_script(people: People) {
    let script = json!({"script": {"script": "doc['ssn'].value != '111'"}});
    let role = || Restriction::new(vec![parsed(&script)], &[vec!["~ssn".to_owned()]]);
    let masked = Restriction {
        masks: Some(Masked(Arc::new(Stars))),
        ..role()
    };
    let ages = json!({"query": {"script": {"script": "doc['age'].size() == 0"}}});

    assert_eq!(ids(&people.search(&json!({}), role())), ["2", "3"]);
    assert_eq!(ids(&people.search(&json!({}), masked)), ["2", "3"]);
    assert_eq!(ids(&people.search(&ages, role())), ["2", "3"]);
}

#[rstest]
#[case::values("doc['ssn'].value", "No field found for [ssn] in mapping")]
#[case::source(
    "params._source.ssn.length()",
    "Cannot invoke \"Object.getClass()\" because \"callArgs[0]\" is null"
)]
fn a_script_does_not_see_a_hidden_field(
    people: People,
    #[case] script: &str,
    #[case] reason: &str,
) {
    let body = json!({"script_fields": {"a": {"script": script}}});

    let error = people.try_search_in("people", &body, hidden_ssn());

    assert_eq!(root(&error.unwrap_err()), reason);
}

/// A derived field is hidden as any other, and its script does not see the fields that are.
#[rstest]
fn a_derived_field_tells_nothing_of_a_hidden_one(people: People) {
    let own = json!({"derived": {"a": {
        "type": "keyword", "script": "if (doc.containsKey('ssn')) { emit('seen') } emit('' + params._source.ssn)",
    }}, "fields": ["a"], "size": 1});
    let hidden = Restriction::new(vec![], &[vec!["~ssn".to_owned(), "~a".to_owned()]]);

    let found = people.search(&own, hidden_ssn());
    let mapped = json!({"derived": {"a": {"type": "long"}, "b": {"type": "long"}}});
    let mapped = Mappings::parse(&mapped).unwrap();

    assert_eq!(found.hits[0]["fields"]["a"], json!(["null"]));
    let shown = hidden.fields.unwrap().mappings(&mapped).derived;
    assert_eq!(shown.into_keys().collect::<Vec<_>>(), ["b"]);
}

#[rstest]
#[case::derived(json!({"derived": {"a": {"type": "long", "script": "emit(1)"}}, "query": {"term": {"a": 1}}}))]
#[case::filter(json!({"query": {"script": {"script": "true"}}}))]
#[case::sort(json!({"sort": {"_script": {"type": "number", "script": "1"}}}))]
#[case::field(json!({"script_fields": {"a": {"script": "1"}}}))]
fn nobody_with_masked_fields_runs_a_script(people: People, #[case] body: Value) {
    let masked = Restriction {
        masks: Some(Masked(Arc::new(Stars))),
        ..Restriction::default()
    };

    let error = people.try_search_in("people", &body, masked).unwrap_err();

    assert_eq!(
        root(&error),
        "a script is not supported by Edgewit yet for a user whose roles mask fields (masked_fields) on [people]"
    );
}
