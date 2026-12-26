//! `_field_caps` with an `index_filter`: the indices that cannot have a document it matches are left out.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/field-caps/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Edgewit's own tests hold its reading of the queries against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/search/tests/index_filters.json");

/// The indices of the list: a name that starts and ends as the queries expect.
struct Indices {
    name: String,
}

impl Indices {
    async fn new(list: &Value) -> Self {
        let name = unique_name("index-filters");
        for key in ["a", "b"] {
            let index = &list["indices"][key];
            let settings = json!({"number_of_shards": 1, "number_of_replicas": 0});
            let body = json!({"settings": settings, "mappings": index["mappings"]});
            put_index(&format!("{name}-{key}"), Some(&body)).await;
            for (id, document) in index["documents"].as_array().unwrap().iter().enumerate() {
                let path = format!("/{name}-{key}/_doc/{id}?refresh=true");
                let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
                assert_eq!(status, 201, "{answer}");
            }
        }
        Self { name }
    }

    fn named(&self, text: &str) -> String {
        text.replace("<a>", &format!("{}-a", self.name))
            .replace("<b>", &format!("{}-b", self.name))
    }

    async fn caps(&self, params: &str, body: &str) -> Value {
        let path = self.named(&format!("/<a>,<b>/_field_caps?{params}"));
        call("POST", &path, Some(&self.named(body))).await.1
    }

    /// The indices in `answer`, or its error.
    fn kept(answer: &Value) -> Value {
        if let Some(cause) = answer.pointer("/error/root_cause/0") {
            return json!([answer["error"]["type"], cause["type"], cause["reason"]]);
        }
        let names = answer["indices"].as_array().unwrap().iter();
        names
            .map(|name| name.as_str().unwrap().rsplit('-').next().unwrap())
            .collect()
    }

    async fn delete(self) {
        for key in ["a", "b"] {
            delete_index_quietly(&format!("{}-{key}", self.name)).await;
        }
    }
}

#[rstest]
#[tokio::test]
async fn indices_are_kept_as_listed() {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let indices = Indices::new(&list).await;
    let mut others = Vec::new();
    for case in list["answers"].as_array().unwrap() {
        let body = json!({"index_filter": case[0]}).to_string();
        let found = Indices::kept(&indices.caps("fields=at", &body).await);
        if found != case[1] {
            others.push(format!("{body}\n  {}\n  {found}", case[1]));
        }
    }
    indices.delete().await;
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// An index that is left out counts as none that lacks the field, and an alias's own filter as nothing.
#[rstest]
#[tokio::test]
async fn an_index_that_is_left_out_is_not_unmapped() {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let indices = Indices::new(&list).await;
    let filter = r#"{"index_filter": {"exists": {"field": "ck"}}}"#;
    let caps = indices
        .caps("fields=at,ck&include_unmapped=true", filter)
        .await;
    let plain = indices.caps("fields=at,ck&include_unmapped=true", "").await;
    let alias = format!("{}-c", indices.name);
    let body = json!({"filter": {"match_none": {}}}).to_string();
    let path = indices.named(&format!("/<a>/_alias/{alias}"));
    ok("PUT", &path, Some(&body)).await;
    let path = format!("/{alias}/_field_caps?fields=at");
    let aliased = call(
        "POST",
        &path,
        Some(r#"{"index_filter": {"range": {"at": {}}}}"#),
    )
    .await;
    indices.delete().await;
    assert_eq!(caps["fields"]["ck"].as_object().unwrap().len(), 1);
    assert_eq!(caps["fields"]["at"].as_object().unwrap().len(), 1);
    assert_eq!(plain["fields"]["ck"].as_object().unwrap().len(), 2);
    assert_eq!(aliased.1["indices"].as_array().unwrap().len(), 1);
}

#[rstest]
#[case::other(r#"{"foo": 1}"#, 2, "request does not support [foo]")]
#[case::fields(r#"{"fields": ["at"]}"#, 2, "request does not support [fields]")]
#[case::list("[1]", 1, "Expected [START_OBJECT] but found [START_ARRAY]")]
#[case::no_query(
    r#"{"index_filter": 5}"#,
    18,
    "[_na] query malformed, must start with start_object"
)]
#[case::empty_query(r#"{"index_filter": {}}"#, 19, "Failed to parse")]
#[case::no_field(r#"{"index_filter": {"term": {}}}"#, 28, "Failed to parse")]
#[case::no_phrase(r#"{"index_filter": {"match_phrase": {}}}"#, 36, "Failed to parse")]
#[case::empty_clause(r#"{"index_filter": {"bool": {"must": {}}}}"#, 37, "Failed to parse")]
#[case::unknown(r#"{"index_filter": {"nope": {}}}"#, 27, "unknown query [nope]")]
#[tokio::test]
async fn a_body_that_is_refused(#[case] body: &str, #[case] col: u64, #[case] reason: &str) {
    let (status, answer) = call("POST", "/_field_caps?fields=at", Some(body)).await;
    let error = json!({"type": "parsing_exception", "reason": reason, "line": 1, "col": col});
    assert_eq!(status, 400);
    assert_eq!(answer["error"]["root_cause"], json!([error]));
}

/// The fields are asked for before the body is read.
#[rstest]
#[tokio::test]
async fn fields_are_needed_first() {
    let (status, answer) = call("POST", "/_field_caps", Some(r#"{"foo": 1}"#)).await;
    assert_eq!(status, 400);
    let reason = &answer["error"]["reason"];
    assert_eq!(reason, "specified fields can't be null or empty");
}
