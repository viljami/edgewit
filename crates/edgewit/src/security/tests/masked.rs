//! Field masking (ADR 0040): user `nurse` reads `patients` with `ssn` hashed, `name` hashed with SHA-256 and the last
//! four digits of `phone` replaced, through every endpoint that shows documents; what reads a masked field's indexed
//! values is refused.

use axum::http::{HeaderName, HeaderValue, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Fixture, NEW_PASSWORD, as_login, fixture, reason, restricted::admin};

/// `BLAKE2b` of `123-45-6789` with OpenSearch's default salt, as OpenSearch masks it.
const SSN: &str = "b1adc96997acffd4da43a9a51e667c114c3256c6506e3301bbc2b485d947e090";
/// SHA-256 of `Ann`.
const NAME: &str = "17239b6e250110330eda64a29c610bf146f89883371fab093feda03bec61b646";

/// `patients` with one document and user `nurse`, whose role masks `ssn`, `name`, `phone` and the number `age`, which
/// stays as it is, as in OpenSearch.
async fn patients() -> (Fixture, (HeaderName, HeaderValue)) {
    let fixture = fixture();
    let server = &fixture.server;
    let mappings = json!({"mappings": {"properties": {
        "name": {"type": "keyword"}, "ssn": {"type": "keyword"},
        "phone": {"type": "keyword"}, "age": {"type": "integer"}, "ward": {"type": "keyword"}
    }}});
    admin(server, "PUT", "/patients", &mappings).await;
    let doc = json!({"name": "Ann", "ssn": "123-45-6789", "phone": "555-0199", "age": 40, "ward": "east"});
    admin(server, "PUT", "/patients/_doc/1", &doc).await;
    admin(server, "POST", "/patients/_refresh", &json!({})).await;
    let role = json!({
        "cluster_permissions": ["cluster_composite_ops"],
        "index_permissions": [{
            "index_patterns": ["patients"],
            "masked_fields": ["ssn", "name::SHA-256", "phone::/[0-9]{4}$/::XXXX", "age"],
            "allowed_actions": ["read"]
        }]
    });
    let api = "/_plugins/_security/api";
    admin(server, "PUT", &format!("{api}/roles/masked"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["masked"]});
    admin(server, "PUT", &format!("{api}/internalusers/nurse"), &user).await;
    (fixture, as_login("nurse", NEW_PASSWORD))
}

/// The document as `nurse` sees it.
fn masked() -> Value {
    json!({"name": NAME, "ssn": SSN, "phone": "555-XXXX", "age": 40, "ward": "east"})
}

#[rstest]
#[case::index_path("/patients/_search")]
#[case::every_index("/_search")]
#[case::scroll("/patients/_search?scroll=1m")]
#[tokio::test]
async fn a_search_shows_masked_values(#[case] path: &str) {
    let (fixture, (name, value)) = patients().await;
    let body = json!({"query": {"match_all": {}}, "fields": ["ssn"]});

    let answer: Value = fixture
        .server
        .post(path)
        .add_header(name, value)
        .json(&body)
        .await
        .json();

    let hit = &answer["hits"]["hits"][0];
    assert_eq!(hit["_source"], masked());
    assert_eq!(hit["fields"]["ssn"], json!([SSN]));
}

#[tokio::test]
async fn a_term_query_on_the_real_value_still_matches() {
    let (fixture, (name, value)) = patients().await;
    let body = json!({"query": {"term": {"ssn": "123-45-6789"}}});

    let answer: Value = fixture
        .server
        .post("/patients/_search")
        .add_header(name, value)
        .json(&body)
        .await
        .json();

    assert_eq!(answer["hits"]["total"]["value"], 1);
    assert_eq!(answer["hits"]["hits"][0]["_source"]["ssn"], SSN);
}

#[tokio::test]
async fn top_hits_show_masked_values() {
    let (fixture, (name, value)) = patients().await;
    let body = json!({"size": 0, "aggs": {"top": {"top_hits": {"size": 1}}}});

    let answer: Value = fixture
        .server
        .post("/patients/_search")
        .add_header(name, value)
        .json(&body)
        .await
        .json();

    assert_eq!(
        answer["aggregations"]["top"]["hits"]["hits"][0]["_source"],
        masked()
    );
}

#[tokio::test]
async fn get_and_mget_show_masked_values() {
    let (fixture, (name, value)) = patients().await;

    let got: Value = fixture
        .server
        .get("/patients/_doc/1")
        .add_header(name.clone(), value.clone())
        .await
        .json();
    let many: Value = fixture
        .server
        .post("/patients/_mget")
        .add_header(name, value)
        .json(&json!({"ids": ["1"]}))
        .await
        .json();

    assert_eq!(got["_source"], masked());
    assert_eq!(many["docs"][0]["_source"], masked());
}

#[rstest]
#[case::terms_aggregation(json!({"aggs": {"x": {"terms": {"field": "ssn"}}}}), "an aggregation on masked field [ssn]")]
#[case::rare_terms(json!({"aggs": {"x": {"rare_terms": {"field": "ssn"}}}}), "an aggregation on masked field [ssn]")]
#[case::inside_a_matrix(
    json!({"aggs": {"x": {"adjacency_matrix": {"filters": {"every": {"match_all": {}}}}, "aggs": {"y": {"terms": {"field": "ssn"}}}}}}),
    "an aggregation on masked field [ssn]"
)]
#[case::significant_words(json!({"aggs": {"x": {"significant_text": {"field": "ssn"}}}}), "an aggregation on masked field [ssn]")]
#[case::keyword_subfield(json!({"aggs": {"x": {"cardinality": {"field": "name.keyword"}}}}), "an aggregation on masked field [name.keyword]")]
#[case::missing_in_a_filter(json!({"aggs": {"x": {"filter": {"match_all": {}}, "aggs": {"y": {"missing": {"field": "ssn"}}}}}}), "an aggregation on masked field [ssn]")]
#[case::sort(json!({"sort": [{"phone": "asc"}]}), "a sort on masked field [phone]")]
#[case::masked_number(json!({"aggs": {"x": {"max": {"field": "age"}}}}), "an aggregation on masked field [age]")]
#[tokio::test]
async fn reading_indexed_values_of_a_masked_field_is_refused(
    #[case] body: Value,
    #[case] what: &str,
) {
    let (fixture, (name, value)) = patients().await;

    let response = fixture
        .server
        .post("/patients/_search")
        .add_header(name, value)
        .json(&body)
        .await;

    assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
    assert_eq!(
        response.json::<Value>()["error"]["type"],
        "security_exception"
    );
    assert!(reason(&response).starts_with(what), "{}", reason(&response));
}

/// `explain` would name the word that a query with a guess found.
#[rstest]
#[case::in_the_body("/patients/_search", json!({"explain": true}))]
#[case::in_the_url("/patients/_search?explain=true", json!({}))]
#[tokio::test]
async fn explain_is_refused(#[case] path: &str, #[case] mut body: Value) {
    let (fixture, (name, value)) = patients().await;
    body["query"] = json!({"fuzzy": {"ssn": "123-45-6780"}});

    let response = fixture
        .server
        .post(path)
        .add_header(name, value)
        .json(&body)
        .await;

    assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
    assert!(!response.text().contains("123-45-6789"));
}

#[tokio::test]
async fn an_aggregation_on_an_unmasked_field_is_answered() {
    let (fixture, (name, value)) = patients().await;
    let body = json!({"size": 0, "aggs": {"x": {"terms": {"field": "ward"}}}});

    let response = fixture
        .server
        .post("/patients/_search")
        .add_header(name, value)
        .json(&body)
        .await;

    assert_eq!(
        response.status_code(),
        StatusCode::OK,
        "{}",
        response.text()
    );
}

/// `significant_text` reads the documents as the user may.
#[tokio::test]
async fn words_of_a_masked_field_are_those_of_its_mask() {
    let (fixture, (name, value)) = patients().await;
    let words = json!({"significant_text": {
        "field": "ward", "source_fields": ["ssn", "phone", "age", "ward"], "min_doc_count": 1,
    }});
    let other = json!({"ward": "west"});
    let path = "/patients/_doc/2?refresh=true";
    admin(&fixture.server, "PUT", path, &other).await;

    let answer: Value = fixture
        .server
        .post("/patients/_search")
        .add_header(name, value)
        .json(&json!({"size": 0, "query": {"term": {"ward": "east"}}, "aggs": {"x": words}}))
        .await
        .json();

    let buckets = answer["aggregations"]["x"]["buckets"].as_array();
    let mut keys: Vec<&Value> = buckets.unwrap().iter().map(|one| &one["key"]).collect();
    keys.sort_by_key(ToString::to_string);
    assert_eq!(keys, ["40", "555-XXXX", SSN, "east"]);
}

#[tokio::test]
async fn admin_reads_the_real_values() {
    let (fixture, _) = patients().await;
    let (name, value) = super::as_user("admin");

    let got: Value = fixture
        .server
        .get("/patients/_doc/1")
        .add_header(name, value)
        .await
        .json();

    assert_eq!(got["_source"]["ssn"], "123-45-6789");
}

#[tokio::test]
async fn a_masked_fields_entry_that_cannot_be_read_is_refused() {
    let fixture = fixture();
    let (name, value) = super::as_user("admin");
    let role = json!({"index_permissions": [{
        "index_patterns": ["patients"],
        "masked_fields": ["ssn::NOPE"],
        "allowed_actions": ["read"]
    }]});

    let response = fixture
        .server
        .put("/_plugins/_security/api/roles/bad")
        .add_header(name, value)
        .json(&role)
        .await;

    assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.json::<Value>()["reason"],
        "masked_fields (field masking) [ssn::NOPE]: Invalid algorithm NOPE"
    );
}

/// A completion shows its document as a search does, and one from a masked field is refused.
#[tokio::test]
async fn a_completion_shows_masked_values() {
    let (fixture, (name, value)) = patients().await;
    let server = &fixture.server;
    let seek = json!({"type": "completion"});
    let mappings = json!({"properties": {"seek": seek}});
    admin(server, "PUT", "/patients/_mapping", &mappings).await;
    let doc = json!({"seek": "patient of ward east", "ssn": "123-45-6789"});
    admin(server, "PUT", "/patients/_doc/2?refresh=true", &doc).await;
    let body = json!({"suggest": {"s": {"prefix": "pat", "completion": {"field": "seek"}}}});

    let answer: Value = server
        .post("/patients/_search")
        .add_header(name.clone(), value.clone())
        .json(&body)
        .await
        .json();

    let option = &answer["suggest"]["s"][0]["options"][0];
    assert_eq!(option["text"], "patient of ward east", "{answer}");
    assert_eq!(option["_source"]["ssn"], SSN);

    let body = json!({"suggest": {"s": {"prefix": "1", "completion": {"field": "ssn"}}}});
    let refused = server
        .post("/patients/_search")
        .add_header(name, value)
        .json(&body)
        .await;
    refused.assert_status(StatusCode::FORBIDDEN);
}

/// The contexts of a text would show the values of the field that they come from.
#[tokio::test]
async fn contexts_from_a_masked_field_are_refused() {
    let (fixture, (name, value)) = patients().await;
    let server = &fixture.server;
    let contexts = |path: &str| {
        let context = json!({"name": "c", "type": "category", "path": path});
        json!({"type": "completion", "contexts": [context]})
    };
    let mappings = json!({"properties": {"by_ssn": contexts("ssn"), "by_ward": contexts("ward")}});
    admin(server, "PUT", "/patients/_mapping", &mappings).await;
    let doc =
        json!({"by_ssn": "patient", "by_ward": "patient", "ssn": "123-45-6789", "ward": "east"});
    admin(server, "PUT", "/patients/_doc/2?refresh=true", &doc).await;
    let search = async |field: &str, context: &str| {
        let completion =
            json!({"field": field, "contexts": {"c": {"context": context, "prefix": true}}});
        let body = json!({"suggest": {"s": {"prefix": "pat", "completion": completion}}});
        let search = server.post("/patients/_search").json(&body);
        search.add_header(name.clone(), value.clone()).await
    };

    let shown: Value = search("by_ward", "e").await.json();
    let refused = search("by_ssn", "1").await;

    let option = &shown["suggest"]["s"][0]["options"][0];
    assert_eq!(option["contexts"], json!({"c": ["east"]}), "{shown}");
    refused.assert_status(StatusCode::FORBIDDEN);
    assert!(!refused.text().contains("123-45-6789"));
}
