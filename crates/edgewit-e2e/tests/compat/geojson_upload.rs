//! `_plugins/geospatial/geojson/_upload`: the features of a map become documents.
//! <https://docs.opensearch.org/3.10/dashboards/visualize/geojson-regionmaps/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, unique_name},
};

const PATH: &str = "/_plugins/geospatial/geojson/_upload";
const STATS: &str = "/_plugins/geospatial/_upload/stats";

fn point(id: &str, properties: &Value) -> Value {
    let geometry = json!({"type": "Point", "coordinates": [24.9, 60.2]});
    json!({"type": "Feature", "id": id, "geometry": geometry, "properties": properties})
}

fn body(index: &str, data: &Value) -> String {
    json!({"index": index, "type": "geo_shape", "data": data}).to_string()
}

/// The answer to an upload, without how long it took.
async fn upload(method: &str, body: &str) -> Value {
    let mut answer = ok(method, PATH, Some(body)).await;
    let took = answer.as_object_mut().unwrap().remove("took");
    assert!(took.unwrap().is_u64());
    answer
}

#[tokio::test]
async fn features_become_documents() {
    let index = unique_name("map");
    let first = body(&index, &json!([point("a", &json!({"name": "Kallio"}))]));
    let all_written =
        |total: u64| json!({"errors": false, "total": total, "success": total, "failure": 0});
    assert_eq!(upload("POST", &first).await, all_written(1));
    let more = json!([{"type": "FeatureCollection", "features": [
        point("b", &json!({"name": "Vallila", "size.km2": 2.1})),
        {"type": "feature", "id": "c", "bbox": [1, 2], "geometry": {"type": "Point", "coordinates": [1, 2]}},
    ]}]);
    assert_eq!(upload("PUT", &body(&index, &more)).await, all_written(2));

    // The answer comes when a search finds them.
    let near = json!({"geo_distance": {"distance": "1km", "location": [24.9, 60.2]}});
    let search = json!({"query": near, "sort": "name.keyword"}).to_string();
    let found = ok("POST", &format!("/{index}/_search"), Some(&search)).await;
    let hits = found["hits"]["hits"].as_array().unwrap().iter();
    let shape = json!({"type": "Point", "coordinates": [24.9, 60.2]});
    assert_eq!(
        hits.map(|hit| hit["_source"].clone()).collect::<Vec<_>>(),
        [
            json!({"id": "a", "name": "Kallio", "location": shape}),
            json!({"id": "b", "name": "Vallila", "size": {"km2": 2.1}, "location": shape}),
        ]
    );
    let other = ok("GET", &format!("/{index}/_doc/c"), None).await;
    let shape = json!({"type": "Point", "coordinates": [1, 2]});
    assert_eq!(
        other["_source"],
        json!({"id": "c", "bbox": [1, 2], "location": shape})
    );
    let mapping = ok("GET", &format!("/{index}/_mapping"), None).await;
    let fields = &mapping[&index]["mappings"]["properties"];
    assert_eq!(fields["location"], json!({"type": "geo_shape"}));
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn features_that_are_no_documents_are_told() {
    let index = unique_name("map");
    let data = json!([
        point("a", &json!({})),
        {"type": "Feature", "id": "no-shape"},
        {"type": "Feature", "id": "bad", "geometry": {"type": "Nope"}},
        {"type": "Feature", "geometry": {}, "properties": [1]},
    ]);
    let failure = |id: Value, message: &str| json!({"id": id, "status": 400, "message": message});
    assert_eq!(
        upload("POST", &body(&index, &data)).await,
        json!({
            "errors": true, "total": 4, "success": 1, "failure": 3,
            "failures": [
                failure("no-shape".into(), "IngestProcessorException[java.lang.IllegalArgumentException: key: geometry cannot be null]; nested: IllegalArgumentException[key: geometry cannot be null];"),
                failure("bad".into(), "MapperParsingException[failed to parse field [location] of type [geo_shape]]; nested: XContentParseException[Failed to build [geojson] after last required field arrived]; nested: IllegalArgumentException[No enum constant org.opensearch.geometry.ShapeType.NOPE];"),
                failure(Value::Null, "IngestProcessorException[java.lang.IllegalArgumentException: key: properties is not an instance of type Map but of type [ java.util.ArrayList ]]; nested: IllegalArgumentException[key: properties is not an instance of type Map but of type [ java.util.ArrayList ]];"),
            ],
        })
    );
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn the_pipelines_of_the_index_are_passed_over_but_the_final_one() {
    let index = unique_name("map");
    let named = async |id: &str, field: &str| {
        let pipeline = json!({"processors": [{"set": {"field": field, "value": true}}]});
        let path = format!("/_ingest/pipeline/{id}");
        ok("PUT", &path, Some(&pipeline.to_string())).await;
    };
    let (first, last) = (format!("{index}-first"), format!("{index}-last"));
    named(&first, "first").await;
    named(&last, "last").await;
    let settings = json!({"index.default_pipeline": first, "index.final_pipeline": last});
    let settings = json!({"settings": settings}).to_string();
    ok("PUT", &format!("/{index}"), Some(&settings)).await;
    let elsewhere = json!([point("a", &json!({"_id": "b", "_routing": "r"}))]);
    upload("PUT", &body(&index, &elsewhere)).await;
    let mut found = ok("GET", &format!("/{index}/_doc/b?routing=r"), None).await;
    let source = found["_source"].as_object_mut().unwrap();
    source.remove("location").unwrap();
    assert_eq!(found["_source"], json!({"id": "a", "last": true}));
    delete_index_quietly(&index).await;
    for id in [first, last] {
        ok("DELETE", &format!("/_ingest/pipeline/{id}"), None).await;
    }
}

const NOT_EMPTY: &str = "illegal_argument_exception";

#[rstest]
#[case::nothing(json!({}), 400, NOT_EMPTY, "field [ index ] cannot be empty")]
#[case::number(json!({"index": 3}), 400, NOT_EMPTY, "3 is not an instance of String, but of type [ java.lang.Integer ]")]
#[case::no_type(json!({"index": "x"}), 400, NOT_EMPTY, "field [ type ] cannot be empty")]
#[case::no_data(json!({"index": "x", "type": "geo_shape"}), 500, "null_pointer_exception", "field [ data ] cannot be empty")]
#[case::no_list(json!({"index": "x", "type": "geo_shape", "data": {"a": 1}}), 400, NOT_EMPTY, "{a=1} is not an instance of List, but of type [ java.util.HashMap ]")]
#[case::texts(json!({"index": "x", "type": "geo_shape", "data": ["s"]}), 400, NOT_EMPTY, "s is not an instance of Map, but of type [ java.lang.String ]")]
#[case::no_kind(json!({"index": "x", "type": "geo_shape", "data": [{}]}), 500, "null_pointer_exception", "type cannot be null")]
#[case::no_features(
    json!({"index": "x", "type": "geo_shape", "data": [{"type": "FeatureCollection", "features": 3}]}),
    400, NOT_EMPTY, "features is not an instance of type List, but of type [ java.lang.Integer ]"
)]
#[case::no_geometry(
    json!({"index": "x", "type": "geo_shape", "data": [{"type": "Feature", "geometry": 3}]}),
    400, NOT_EMPTY, "3 is not an instance of Map, but of type [ java.lang.Integer ]"
)]
#[case::unknown_type(
    json!({"index": "x-map", "type": "nope", "data": [{"type": "Feature"}]}),
    400, "mapper_parsing_exception", "Failed to parse mapping [_doc]: No handler for type [nope] declared on field [location]"
)]
#[case::bad_name(
    json!({"index": "X", "type": "geo_shape", "data": [{"type": "Feature"}]}),
    400, "invalid_index_name_exception", "Invalid index name [X], must be lowercase"
)]
#[tokio::test]
async fn a_wrong_body_is_refused(
    #[case] body: Value,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let answer = refused("POST", PATH, Some(&body.to_string())).await;
    assert_eq!(answer, (status, kind.to_owned(), reason.to_owned()));
}

/// OpenSearch leaves an empty index behind.
#[tokio::test]
async fn an_upload_without_features_is_refused() {
    let index = unique_name("map");
    let nothing = body(&index, &json!([{"type": "Polygon"}]));
    let answer = refused("POST", PATH, Some(&nothing)).await;
    let reason = "No valid features are available to index";
    let expected = (500, "illegal_state_exception".to_owned(), reason.to_owned());
    assert_eq!(answer, expected);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn only_put_adds_to_an_index() {
    let index = unique_name("map");
    let body = body(&index, &json!([point("a", &json!({}))]));
    upload("PUT", &body).await;
    let kind = "resource_already_exists_exception".to_owned();
    let answer = refused("POST", PATH, Some(&body)).await;
    assert_eq!(answer, (400, kind, index.clone()));
    upload("PUT", &body).await;
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn uploads_are_counted() {
    let index = unique_name("map");
    let before = ok("GET", STATS, None).await;
    let data = json!([point("a", &json!({})), {"type": "Feature"}]);
    upload("POST", &body(&index, &data)).await;
    call("POST", PATH, Some("{}")).await;
    let after = ok("GET", STATS, None).await;
    let grew = |name: &str| {
        let count = |stats: &Value| stats["total"][name].as_u64().unwrap();
        count(&after) - count(&before)
    };
    // Other tests upload at the same time.
    assert!(grew("request_count") >= 2);
    assert!(grew("upload") >= 2);
    assert!(grew("success") >= 1);
    assert!(grew("failed") >= 1);
    grew("duration");
    let metrics = after["metrics"].as_array().unwrap();
    let mut own = metrics
        .iter()
        .filter(|metric| metric["upload"] == 2 && metric["failed"] == 1);
    let metric = own.next().unwrap().as_object().unwrap();
    assert!(metric["node_id"].is_string() && metric["id"].is_string());
    assert_eq!(
        (&metric["type"], &metric["success"]),
        (&json!("geojson"), &json!(1))
    );
    assert!(metric["duration"].is_u64());
    assert_eq!(metric.len(), 7);
    delete_index_quietly(&index).await;
}
