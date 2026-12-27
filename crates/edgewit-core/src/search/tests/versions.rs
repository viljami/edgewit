//! `version` fields (ADR 0390): found as they are written, and ordered by their numbers.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::{mapping::Mappings, search::describe};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "v": {"type": "version", "store": true},
        "ni": {"type": "version", "index": false},
        "nd": {"type": "version", "doc_values": false},
        "nn": {"type": "version", "index": false, "doc_values": false},
    }}))
    .unwrap()
}

#[fixture]
fn agents() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = mappings();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    let versions = [
        json!("2.10.0"),
        json!("2.9.1"),
        json!("2.9.1-RC.1"),
        json!(["10.0.0+b1", "0.1.0", "0.1.0"]),
        Value::Null,
    ];
    for (id, version) in versions.iter().enumerate() {
        let document = json!({"v": version, "ni": version, "nd": version, "nn": version});
        items.put(&id.to_string(), &document);
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
#[case::whole(json!({"term": {"v": "2.9.1"}}), "1")]
#[case::without_its_build(json!({"term": {"v": "10.0.0"}}), "")]
#[case::in_any_case(json!({"term": {"v": {"value": "2.9.1-rc.1", "case_insensitive": true}}}), "2")]
#[case::among_the_keys(json!({"term": {"ni": "2.9.1"}}), "")]
#[case::without_a_column(json!({"term": {"nd": "2.9.1"}}), "1")]
#[case::several(json!({"terms": {"v": ["2.9.1", "2.10.0"]}}), "01")]
#[case::from(json!({"range": {"v": {"gte": "2.9.1"}}}), "013")]
#[case::above(json!({"range": {"v": {"gt": "2.9.1"}}}), "03")]
#[case::below(json!({"range": {"v": {"lt": "2.9.1"}}}), "23")]
#[case::between_builds(json!({"range": {"ni": {"gte": "10.0.0", "lte": "10.0.0+zz"}}}), "3")]
#[case::a_range_without_a_column(json!({"range": {"nd": {"gt": "2.9.1"}}}), "03")]
#[case::any(json!({"range": {"v": {}}}), "0123")]
#[case::there(json!({"exists": {"field": "ni"}}), "0123")]
#[case::there_without_a_column(json!({"exists": {"field": "nd"}}), "0123")]
#[case::kept_nowhere(json!({"range": {"nn": {}}}), "")]
#[case::a_start(json!({"prefix": {"v": "2.9"}}), "12")]
#[case::a_start_whose_case_counts(json!({"prefix": {"v": {"value": "2.9.1-rc", "case_insensitive": true}}}), "")]
#[case::a_pattern_in_small_letters(json!({"wildcard": {"v": {"value": "*RC*", "case_insensitive": true}}}), "")]
#[case::a_pattern(json!({"wildcard": {"v": "*RC*"}}), "2")]
#[case::a_regular_expression(json!({"regexp": {"v": "2\\.9\\.1.*"}}), "12")]
#[case::almost(json!({"fuzzy": {"v": "2.9.2"}}), "1")]
fn versions_are_found(agents: Items, #[case] query: Value, #[case] expected: &str) {
    let mut ids = agents.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids.concat(), expected);
}

/// As a word in a field without norms: of 4 documents with 5 versions, one has it.
#[rstest]
fn a_version_scores_by_how_rare_it_is(agents: Items) {
    let found = agents
        .search(&json!({"query": {"term": {"v": {"value": "2.9.1", "boost": 2}}}}))
        .unwrap();
    let score = found.hits[0]["_score"].as_f64().unwrap();
    let rare = (1.0_f64 + 3.5 / 1.5).ln();
    let length = 1.2 * (0.25 + 0.75 * 4.0 / 5.0);
    assert!(
        (score - 2.0 * rare / (1.0 + length)).abs() < 1e-6,
        "{score}"
    );
}

/// Each version with the start is a clause of its own when the query says so; a pattern scores its boost all the same.
#[rstest]
#[case::a_start("prefix", "2.9.1-", false)]
#[case::a_pattern("wildcard", "2.9.1-*", true)]
fn a_pattern_does_not_score_by_its_terms(
    agents: Items,
    #[case] kind: &str,
    #[case] text: &str,
    #[case] is_constant: bool,
) {
    let query = json!({kind: {"v": {"value": text, "rewrite": "scoring_boolean"}}});
    let found = agents.search(&json!({ "query": query })).unwrap();
    assert_eq!(found.hits.len(), 1);
    assert_eq!(found.hits[0]["_score"] == json!(1.0), is_constant);
}

#[rstest]
fn versions_are_ordered(agents: Items) {
    let up = json!({"sort": ["v"], "docvalue_fields": ["v"], "stored_fields": ["v"]});
    assert_eq!(agents.ids(&up).concat(), "32104");
    assert_eq!(
        agents.ids(&json!({"sort": [{"v": "desc"}]})).concat(),
        "30124"
    );
    let hits = agents.search(&up).unwrap().hits;
    let key = "00000000000000000002.00000000000000000009.00000000000000000001-rc.1";
    assert_eq!(hits[1]["sort"], json!([key]));
    assert_eq!(hits[1]["fields"]["v"], json!(["2.9.1-RC.1", key]));
}

#[rstest]
#[case::no_version(json!({"query": {"range": {"v": {"gt": "2", "lt": 3}}}}), "Failed to create range query for field [v]. Lower term: [[32]], Upper term: [3]")]
#[case::a_range_kept_nowhere(json!({"query": {"range": {"nn": {"gt": "2.0.0"}}}}), "Failed to create range query for field [nn]. Lower term: [[32 2e 30 2e 30]], Upper term: [null]")]
#[case::a_term_kept_nowhere(json!({"query": {"term": {"nn": "2.0.0"}}}), "failed to create query: Field [nn] is neither indexed nor has doc_values enabled")]
#[case::a_start(json!({"query": {"prefix": {"ni": "2"}}}), "failed to create query: Prefix queries require the field to be indexed")]
#[case::almost(json!({"query": {"fuzzy": {"ni": "2"}}}), "failed to create query: Fuzzy queries require the field to be indexed")]
#[case::a_sort(json!({"sort": ["nd"]}), "Field [nd] does not have doc_values enabled")]
#[case::groups(json!({"collapse": {"field": "v"}}), "unknown type for collapse field `v`, only keywords and numbers are accepted")]
fn what_a_field_lacks_is_said(agents: Items, #[case] body: Value, #[case] reason: &str) {
    let error = agents.search(&body).unwrap_err();
    let cause = error.detail.unwrap().cause.unwrap();
    assert_eq!(cause.reason, reason);
}

const TWO: &str = "00000000000000000002.00000000000000000000.00000000000000000000~";

fn coded(text: &str) -> String {
    let bytes: Vec<String> = text.bytes().map(|byte| format!("{byte:x}")).collect();
    format!("[{}]", bytes.join(" "))
}

#[rstest]
#[case::a_term(json!({"term": {"v": "2.0.0"}}), "IndexOrDocValuesQuery(indexQuery=v:2.0.0, dvQuery=v._normalized:[[32 2e 30 2e 30] TO [32 2e 30 2e 30]])".to_owned())]
#[case::terms(json!({"terms": {"nd": ["2.0.0", "1.0.0"]}}), "nd:(1.0.0 2.0.0)".to_owned())]
#[case::terms_beside_the_column(json!({"terms": {"v": ["2.0.0", "1.0.0"]}}), "IndexOrDocValuesQuery(indexQuery=v:(1.0.0 2.0.0), dvQuery=v._normalized:(1.0.0 2.0.0))".to_owned())]
#[case::above(json!({"range": {"nd": {"gt": "2.0.0"}}}), format!("nd._normalized:{{{TWO} TO *]"))]
#[case::up_to(json!({"range": {"nd": {"lte": "2.0.0"}}}), format!("nd._normalized:[* TO {TWO}]"))]
#[case::the_column_above(json!({"range": {"ni": {"gte": "2.0.0"}}}), format!("ni._normalized:[{} TO *}}", coded(TWO)))]
#[case::the_column_below(json!({"range": {"ni": {"lt": "2.0.0"}}}), format!("ni._normalized:{{* TO {}}}", coded(TWO)))]
fn a_query_is_described(#[case] query: Value, #[case] expected: String) {
    let node = crate::json_tree::parse(&query.to_string()).unwrap();
    let query = crate::search::query::parse(&node).unwrap();
    assert_eq!(describe::describe(&query, &mappings()), expected);
}
