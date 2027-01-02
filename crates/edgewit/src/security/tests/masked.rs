//! Field masking (ADR 0040): user `nurse` reads `patients` with `ssn` hashed, `name` hashed with SHA-256 and the last
//! four digits of `phone` replaced, through every endpoint that shows documents, and what counts or sorts by them; what
//! reads the real values is refused.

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
        "cluster_permissions": ["cluster_composite_ops", "cluster:admin/opensearch/*"],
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

/// As in OpenSearch: a document that a guess finds would tell that it is right.
#[rstest]
#[case::search("/patients/_search", json!({"query": {"term": {"ssn": "123-45-6789"}}}), "/hits/total/value", json!(0))]
#[case::range("/patients/_search", json!({"query": {"range": {"ssn": {"gte": "123"}}}}), "/hits/total/value", json!(0))]
#[case::count("/patients/_count", json!({"query": {"prefix": {"phone": "555"}}}), "/count", json!(0))]
#[case::sql("/_plugins/_sql", json!({"query": "SELECT ward FROM patients WHERE ssn = '123-45-6789'"}), "/total", json!(0))]
#[case::has_one("/patients/_count", json!({"query": {"exists": {"field": "ssn"}}}), "/count", json!(1))]
#[case::sql_join(
    "/_plugins/_sql", json!({"query": "SELECT p.ward FROM patients p JOIN (SELECT '123-45-6789' AS ssn) AS g ON p.ssn = g.ssn"}),
    "/total", json!(0)
)]
#[tokio::test]
async fn a_query_finds_no_document_by_a_real_value(
    #[case] path: &str,
    #[case] body: Value,
    #[case] at: &str,
    #[case] expected: Value,
) {
    let (fixture, (name, value)) = patients().await;

    let search = fixture.server.post(path).json(&body);
    let answer: Value = search.add_header(name, value).await.json();

    assert_eq!(answer.pointer(at), Some(&expected), "{answer}");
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
#[case::masked_number_sort(json!({"sort": [{"age": "asc"}]}), "a sort on masked field [age]")]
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

/// Each kind of request that counts or sorts the values of a masked field has their masks.
#[rstest]
#[case::terms(
    "/patients/_search", json!({"aggs": {"x": {"terms": {"field": "ssn"}}}}),
    "/aggregations/x/buckets", json!([{"key": SSN, "doc_count": 1}])
)]
#[case::hits_of_a_mask(
    "/patients/_search", json!({"aggs": {"x": {"terms": {"field": "ssn"}, "aggs": {"y": {"top_hits": {}}}}}}),
    "/aggregations/x/buckets/0/y/hits/hits/0/_source", masked()
)]
#[case::groups(
    "/patients/_search", json!({"collapse": {"field": "ssn", "inner_hits": {"name": "y"}}}),
    "/hits/hits/0/inner_hits/y/hits/hits/0/_source", masked()
)]
#[case::script(
    "/patients/_search", json!({"script_fields": {"x": {"script": "doc['phone'].value + params._source.ssn"}}}),
    "/hits/hits/0/fields/x/0", json!(format!("555-XXXX{SSN}"))
)]
#[case::script_of_a_query(
    "/patients/_count", json!({"query": {"script": {"script": "doc['ssn'].value == '123-45-6789'"}}}),
    "/count", json!(0)
)]
#[case::no_suggestion(
    "/patients/_search", json!({"suggest": {"x": {"text": "555-0198", "term": {"field": "phone"}}}}),
    "/suggest/x/0/options", json!([])
)]
#[case::words(
    "/patients/_termvectors/1?fields=phone,ssn&term_statistics=true", json!({}),
    "/term_vectors/phone/terms", json!({"555-XXXX": {
        "doc_freq": 0, "ttf": 0, "term_freq": 1, "tokens": [{"position": 0, "start_offset": 0, "end_offset": 8}]
    }})
)]
#[case::explained(
    "/patients/_explain/1", json!({"query": {"term": {"phone": "555-0199"}}}),
    "/matched", json!(false)
)]
#[case::replaced(
    "/patients/_search", json!({"aggs": {"x": {"terms": {"field": "phone", "include": "555-X*"}}}}),
    "/aggregations/x/buckets", json!([{"key": "555-XXXX", "doc_count": 1}])
)]
#[case::sort("/patients/_search", json!({"sort": ["name"]}), "/hits/hits/0/sort", json!([NAME]))]
#[case::sql("/_plugins/_sql", json!({"query": "SELECT phone, count(*) FROM patients GROUP BY phone"}), "/datarows", json!([["555-XXXX", 1]]))]
#[case::sql_join(
    "/_plugins/_sql", json!({"query": "SELECT a.phone, b.phone FROM patients a JOIN patients b ON a.phone = b.phone"}),
    "/datarows", json!([["555-XXXX", "555-XXXX"]])
)]
#[case::ppl("/_plugins/_ppl", json!({"query": "source=patients | sort phone | fields phone"}), "/datarows", json!([["555-XXXX"]]))]
#[tokio::test]
async fn masked_values_are_counted_and_sorted_by(
    #[case] path: &str,
    #[case] body: Value,
    #[case] at: &str,
    #[case] expected: Value,
) {
    let (fixture, (name, value)) = patients().await;

    let response = fixture
        .server
        .post(path)
        .add_header(name, value)
        .json(&body)
        .await;

    let answer: Value = response.json();
    assert_eq!(answer.pointer(at), Some(&expected), "{answer}");
}

/// A query with a guess finds nothing that `explain` could name.
#[rstest]
#[case::in_the_body("/patients/_search", json!({"explain": true}))]
#[case::in_the_url("/patients/_search?explain=true", json!({}))]
#[tokio::test]
async fn explain_names_no_real_value(#[case] path: &str, #[case] mut body: Value) {
    let (fixture, (name, value)) = patients().await;
    body["query"] = json!({"fuzzy": {"ssn": "123-45-6780"}});

    let response = fixture
        .server
        .post(path)
        .add_header(name, value)
        .json(&body)
        .await;

    let answer: Value = response.json();
    assert_eq!(answer["hits"]["total"]["value"], 0, "{answer}");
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

/// A completion shows its document as a search does, and a masked field that is none is not one for its user either.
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
    refused.assert_status(StatusCode::BAD_REQUEST);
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
