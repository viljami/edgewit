//! How large mappings may grow, and how deep and large one document may be: `index.mapping.*.limit`.
//! <https://docs.opensearch.org/3.10/mappings/mapping-explosion/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

pub type Refusal = (u16, String, String);

/// `count` keyword fields, `<prefix>0`, `<prefix>1`...
fn keywords(prefix: &str, count: usize) -> Map<String, Value> {
    (0..count)
        .map(|n| (format!("{prefix}{n}"), json!({"type": "keyword"})))
        .collect()
}

/// `count` empty `nested` fields.
fn nested(count: usize) -> Map<String, Value> {
    (0..count)
        .map(|n| (format!("n{n}"), json!({"type": "nested"})))
        .collect()
}

/// The properties of a field `o` in `objects` objects named `o`: `objects + 1` levels.
fn deep(objects: usize) -> Value {
    let field = (0..objects).fold(
        json!({"type": "keyword"}),
        |field, _| json!({"properties": {"o": field}}),
    );
    json!({"o": field})
}

/// A document of `levels` levels: a value in `levels - 1` objects.
fn deep_document(levels: usize) -> Value {
    (0..levels).fold(json!("v"), |value, _| json!({"o": value}))
}

pub fn illegal(reason: &str) -> Refusal {
    (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    )
}

/// Creates `name` with `settings` and `properties`: the status, `error.type` and `error.reason`.
async fn create(name: &str, settings: &Value, properties: impl Into<Value>) -> Refusal {
    let body = json!({"settings": settings, "mappings": {"properties": properties.into()}});
    let response = put_index(name, Some(&body)).await;
    let status = response.status().as_u16();
    let answer: Value = response.json().await.unwrap();
    let text = |field: &str| {
        answer["error"][field]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    (status, text("type"), text("reason"))
}

/// Creates an index with `settings` and `properties`.
pub async fn created(settings: &Value, properties: impl Into<Value>) -> String {
    let name = unique_name("limits-mapping");
    let (status, _, reason) = create(&name, settings, properties).await;
    assert_eq!(status, 200, "{reason}");
    name
}

async fn write(index: &str, id: &str, document: &Value) -> (StatusCode, Value) {
    let path = format!("/{index}/_doc/{id}?refresh=true");
    call("PUT", &path, Some(&document.to_string())).await
}

fn over_a_limit(what: &str, limit: usize) -> String {
    format!("Limit of {what} [{limit}] has been exceeded")
}

fn over_depth(limit: usize) -> String {
    let object = vec!["o"; limit].join(".");
    format!("Limit of mapping depth [{limit}] has been exceeded due to object field [{object}]")
}

#[rstest]
#[case::fields(json!({}), keywords("f", 1000).into(), keywords("f", 1001).into(), over_a_limit("total fields", 1000))]
#[case::objects_count_as_fields(
    json!({"index.mapping.total_fields.limit": 3}),
    json!({"o": {"properties": keywords("f", 2)}}),
    json!({"o": {"properties": keywords("f", 3)}}),
    over_a_limit("total fields", 3)
)]
#[case::multi_fields_count_as_fields(
    json!({"index.mapping.total_fields.limit": 3}),
    json!({"t": {"type": "text", "fields": keywords("f", 2)}}),
    json!({"t": {"type": "text", "fields": keywords("f", 3)}}),
    over_a_limit("total fields", 3)
)]
#[case::depth(json!({}), deep(19), deep(20), over_depth(20))]
#[case::depth_of_a_dotted_name(
    json!({"index.mapping.depth.limit": 3}),
    json!({"o.o.o": {"type": "keyword"}}),
    json!({"o.o.o.o": {"type": "keyword"}}),
    over_depth(3)
)]
#[case::nested_fields(json!({}), nested(50).into(), nested(51).into(), over_a_limit("nested fields", 50))]
#[case::nested_in_nested(
    json!({"index.mapping.nested_fields.limit": 1}),
    json!({"a": {"type": "nested", "properties": {"b": {"type": "object"}}}}),
    json!({"a": {"type": "nested", "properties": {"b": {"type": "nested"}}}}),
    over_a_limit("nested fields", 1)
)]
#[case::field_name(
    json!({"index.mapping.field_name_length.limit": 25}),
    json!({"o": {"properties": {"a".repeat(25): {"type": "keyword"}}}}),
    json!({"o": {"properties": {"a".repeat(26): {"type": "keyword"}}}}),
    format!("Field name [{}] is longer than the limit of [25] characters", "a".repeat(26))
)]
#[tokio::test]
async fn a_new_index_and_a_mapping_update_keep_to_the_limits(
    #[case] settings: Value,
    #[case] fits: Value,
    #[case] too_large: Value,
    #[case] reason: String,
) {
    let refused_name = unique_name("limits-mapping");

    let fitting = created(&settings, fits).await;
    delete_index_quietly(&fitting).await;
    let index = created(&settings, json!({})).await;
    let at_creation = create(&refused_name, &settings, too_large.clone()).await;
    let update = json!({"properties": too_large}).to_string();
    let as_update = refused("PUT", &format!("/{index}/_mapping"), Some(&update)).await;

    delete_index_quietly(&index).await;
    delete_index_quietly(&refused_name).await;
    assert_eq!(at_creation, illegal(&reason));
    assert_eq!(as_update, illegal(&reason));
}

#[tokio::test]
async fn the_first_limit_passed_is_the_one_reported() {
    let settings = json!({"index.mapping.field_name_length.limit": 25});
    let long_name = || Map::from_iter([("a".repeat(26), json!({"type": "keyword"}))]);
    let too_deep = || deep(20).as_object().unwrap().clone();
    let name_reason = format!(
        "Field name [{}] is longer than the limit of [25] characters",
        "a".repeat(26)
    );
    let cases = [
        (
            [keywords("f", 1001), too_deep()],
            over_a_limit("total fields", 1000),
        ),
        ([too_deep(), long_name()], over_depth(20)),
        ([long_name(), nested(51)], name_reason),
        ([too_deep(), nested(51)], over_depth(20)),
    ];
    for (parts, reason) in cases {
        let name = unique_name("limits-mapping");
        let properties: Map<String, Value> = parts.into_iter().flatten().collect();
        let answer = create(&name, &settings, properties).await;
        delete_index_quietly(&name).await;
        assert_eq!(answer, illegal(&reason));
    }
}

#[tokio::test]
async fn opensearch_s_own_field_names_count_too() {
    let name = unique_name("limits-mapping");
    let settings = json!({"index.mapping.field_name_length.limit": 21});
    let answer = create(&name, &settings, keywords("f", 1)).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        illegal("Field name [_data_stream_timestamp] is longer than the limit of [21] characters")
    );
}

#[tokio::test]
async fn a_document_that_adds_field_1001_is_refused_whole() {
    let index = created(&json!({}), keywords("f", 1000)).await;

    let new_field = write(&index, "1", &json!({"f0": "x", "new": "v"})).await;
    let (known_fields, _) = write(&index, "2", &json!({"f0": "x"})).await;
    let update = json!({"doc": {"new": 1}}).to_string();
    let updated = refused("POST", &format!("/{index}/_update/2"), Some(&update)).await;
    let operations = [
        json!({"index": {"_id": "3"}}),
        json!({"f0": "a"}),
        json!({"index": {"_id": "4"}}),
        json!({"f0": "b", "new": 1}),
        json!({"index": {"_id": "5"}}),
        json!({"f1": "c"}),
    ];
    let lines: Vec<String> = operations.iter().map(ToString::to_string).collect();
    let bulk = lines.join("\n") + "\n";
    let bulk = ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    let (missing, _) = call("GET", &format!("/{index}/_doc/1"), None).await;
    let count = ok("GET", &format!("/{index}/_count"), None).await;
    let mappings = ok("GET", &format!("/{index}/_mapping"), None).await;

    delete_index_quietly(&index).await;
    let reason = over_a_limit("total fields", 1000);
    assert_eq!(new_field.0, StatusCode::BAD_REQUEST, "{}", new_field.1);
    assert_eq!(
        new_field.1["error"],
        json!({
            "root_cause": [{"type": "illegal_argument_exception", "reason": reason}],
            "type": "illegal_argument_exception", "reason": reason,
        })
    );
    assert_eq!(known_fields, StatusCode::CREATED);
    assert_eq!(updated, illegal(&reason));
    let items = bulk["items"].as_array().unwrap();
    let statuses: Vec<_> = items.iter().map(|item| &item["index"]["status"]).collect();
    assert_eq!(statuses, [201, 400, 201], "{bulk}");
    assert_eq!(
        items[1]["index"]["error"],
        json!({"type": "illegal_argument_exception", "reason": reason})
    );
    assert_eq!(missing, StatusCode::NOT_FOUND);
    assert_eq!(count["count"], 3);
    let properties = mappings[&index]["mappings"]["properties"]
        .as_object()
        .unwrap();
    assert_eq!(properties.len(), 1000);
}

#[tokio::test]
async fn one_document_cannot_add_a_thousand_and_one_fields() {
    let index = created(&json!({}), json!({})).await;
    let fields = |count: usize| -> Value {
        (0..count)
            .map(|n| (format!("f{n}"), json!(n)))
            .collect::<Map<_, _>>()
            .into()
    };

    let (status, answer) = write(&index, "1", &fields(1001)).await;
    let (fits, _) = write(&index, "2", &fields(1000)).await;

    delete_index_quietly(&index).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["reason"],
        over_a_limit("total fields", 1000)
    );
    assert_eq!(fits, StatusCode::CREATED);
}

/// The refusal of a document whose `what` goes deeper than `limit`.
fn too_deep(what: &str, limit: usize) -> Value {
    let cause = json!({
        "type": "parse_exception",
        "reason": format!(
            "The depth of the {what} has exceeded the allowed limit of [{limit}]. This limit can be set by changing the \
             [index.mapping.depth.limit] index level setting."
        ),
    });
    json!({
        "root_cause": [cause], "type": "mapper_parsing_exception", "reason": "failed to parse", "caused_by": cause,
    })
}

#[rstest]
#[case::objects(20, deep_document(20), deep_document(21), "field")]
#[case::empty_objects(3, json!({"o": {"o": {}}}), json!({"o": {"o": {"o": {}}}}), "field")]
#[case::objects_in_arrays(3, json!({"l": [{"o": {"a": 1}}]}), json!({"l": [{"o": {"o": {"a": 1}}}]}), "field")]
#[case::arrays(3, json!({"a": [[[1]]]}), json!({"a": [[[[1]]]]}), "nested array field")]
#[case::empty_arrays(3, json!({"a": [[[]]]}), json!({"a": [[[[]]]]}), "nested array field")]
#[case::arrays_in_objects(
    3,
    json!({"a": [{"b": [{"c": [1]}]}]}),
    json!({"a": [{"b": [{"c": [[1]]}]}]}),
    "nested array field"
)]
#[tokio::test]
async fn a_document_is_no_deeper_than_the_limit(
    #[case] limit: usize,
    #[case] fits: Value,
    #[case] deeper: Value,
    #[case] what: &str,
) {
    let settings = json!({"index.mapping.depth.limit": limit});
    let index = created(&settings, json!({})).await;

    let (refused, error) = write(&index, "1", &deeper).await;
    let (accepted, answer) = write(&index, "2", &fits).await;

    delete_index_quietly(&index).await;
    assert_eq!(refused, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"], too_deep(what, limit));
    assert_eq!(accepted, StatusCode::CREATED, "{answer}");
}

#[tokio::test]
async fn what_is_not_mapped_is_not_measured() {
    let settings = json!({"index.mapping.depth.limit": 3});
    let index = created(
        &settings,
        json!({
            "off": {"type": "object", "enabled": false},
            "closed": {"type": "object", "dynamic": false},
        }),
    )
    .await;

    let mut statuses = Vec::new();
    for (id, document) in [
        ("1", json!({"off": deep_document(6)})),
        ("2", json!({"closed": deep_document(6)})),
    ] {
        statuses.push(write(&index, id, &document).await.0);
    }
    let arrays = write(&index, "3", &json!({"closed": {"a": [[[[1]]]]}}))
        .await
        .1;

    delete_index_quietly(&index).await;
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CREATED]);
    assert_eq!(arrays["error"], too_deep("nested array field", 3));
}

/// The refusal of a document with more than `limit` nested objects.
fn too_many_nested(limit: usize) -> Value {
    let reason = format!(
        "The number of nested documents has exceeded the allowed limit of [{limit}]. This limit can be set by changing \
         the [index.mapping.nested_objects.limit] index level setting."
    );
    json!({
        "root_cause": [{"type": "mapper_parsing_exception", "reason": reason}],
        "type": "mapper_parsing_exception", "reason": reason,
    })
}

#[tokio::test]
async fn a_document_holds_10000_nested_objects() {
    let index = created(
        &json!({}),
        json!({"n": {"type": "nested", "properties": {"a": {"type": "long"}}}}),
    )
    .await;

    let objects = |count: usize| json!({"n": vec![json!({"a": 1}); count]});
    let (fits, _) = write(&index, "1", &objects(10_000)).await;
    let (refused, error) = write(&index, "2", &objects(10_001)).await;
    let (missing, _) = call("GET", &format!("/{index}/_doc/2"), None).await;

    delete_index_quietly(&index).await;
    assert_eq!(fits, StatusCode::CREATED);
    assert_eq!(refused, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"], too_many_nested(10_000));
    assert_eq!(missing, StatusCode::NOT_FOUND);
}

#[rstest]
#[case::nulls_do_not_count(json!({"n": [null, {}, {}]}), true)]
#[case::every_nested_field_counts(json!({"n": [{}, {}], "m": {}}), false)]
#[case::objects_in_nested_objects_count(json!({"m": [{"in": [{}, {}]}]}), false)]
#[case::arrays_of_arrays(json!({"n": [[{}], [{}], {}]}), false)]
#[tokio::test]
async fn nested_objects_are_counted_over_the_whole_document(
    #[case] document: Value,
    #[case] accepted: bool,
) {
    let index = created(
        &json!({"index.mapping.nested_objects.limit": 2}),
        json!({
            "n": {"type": "nested"},
            "m": {"type": "nested", "properties": {"in": {"type": "nested"}}},
        }),
    )
    .await;

    let (status, answer) = write(&index, "1", &document).await;

    delete_index_quietly(&index).await;
    if accepted {
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    } else {
        assert_eq!(answer["error"], too_many_nested(2));
    }
}

#[tokio::test]
async fn a_lowered_limit_refuses_only_what_changes_the_mappings() {
    let index = created(&json!({}), keywords("f", 5)).await;
    let mapping = format!("/{index}/_mapping");
    let lower = json!({"index.mapping.total_fields.limit": 3}).to_string();
    ok("PUT", &format!("/{index}/_settings"), Some(&lower)).await;

    let (known, _) = write(&index, "1", &json!({"f4": "x"})).await;
    let (new, _) = write(&index, "2", &json!({"g": "x"})).await;
    let same = json!({"properties": keywords("f", 1)}).to_string();
    let repeated = refused("PUT", &mapping, Some(&same)).await;
    let conflict = json!({"properties": {"f0": {"type": "long"}}}).to_string();
    let conflicting = refused("PUT", &mapping, Some(&conflict)).await;

    delete_index_quietly(&index).await;
    assert_eq!(known, StatusCode::CREATED);
    assert_eq!(new, StatusCode::BAD_REQUEST);
    assert_eq!(repeated, illegal(&over_a_limit("total fields", 3)));
    assert_eq!(
        conflicting,
        illegal("mapper [f0] cannot be changed from type [keyword] to [long]")
    );
}

#[tokio::test]
async fn templates_keep_to_the_limits() {
    let name = unique_name("limits-template");
    let (first, second) = (format!("{name}-a"), format!("{name}-b"));
    let index_template = format!("/_index_template/{name}");
    let component = |fields: Map<String, Value>| {
        json!({"template": {"mappings": {"properties": fields}}}).to_string()
    };
    let over = over_a_limit("total fields", 1000);

    let alone = json!({
        "index_patterns": [format!("{name}-*")],
        "template": {"mappings": {"properties": keywords("f", 1001)}},
    });
    let (alone_status, alone) = call("PUT", &index_template, Some(&alone.to_string())).await;
    let too_large = refused(
        "PUT",
        &format!("/_component_template/{first}"),
        Some(&component(keywords("a", 1001))),
    )
    .await;
    for (part, prefix) in [(&first, "a"), (&second, "b")] {
        let body = component(keywords(prefix, 600));
        ok("PUT", &format!("/_component_template/{part}"), Some(&body)).await;
    }
    let mut composed =
        json!({"index_patterns": [format!("{name}-*")], "composed_of": [first, second]});
    let (_, together) = call("PUT", &index_template, Some(&composed.to_string())).await;
    composed["template"] = json!({"settings": {"index.mapping.total_fields.limit": 1200}});
    ok("PUT", &index_template, Some(&composed.to_string())).await;
    let from_template = format!("{name}-1");
    let index = create(&from_template, &json!({}), keywords("c", 1)).await;

    for path in [
        index_template,
        format!("/_component_template/{first}"),
        format!("/_component_template/{second}"),
    ] {
        call("DELETE", &path, None).await;
    }
    delete_index_quietly(&from_template).await;
    let invalid = |with: &str| {
        let reason =
            format!("composable template [{name}] template after composition{with} is invalid");
        json!({
            "root_cause": [{"type": "illegal_argument_exception", "reason": reason}],
            "type": "illegal_argument_exception", "reason": reason,
            "caused_by": {
                "type": "illegal_argument_exception",
                "reason": format!("invalid composite mappings for [{name}]"),
                "caused_by": {"type": "illegal_argument_exception", "reason": over},
            },
        })
    };
    assert_eq!(alone_status, StatusCode::BAD_REQUEST, "{alone}");
    assert_eq!(alone["error"], invalid(""));
    assert_eq!(too_large, illegal(&over));
    assert_eq!(
        together["error"],
        invalid(&format!(" with component templates [{first}, {second}]"))
    );
    assert_eq!(index, illegal(&over_a_limit("total fields", 1200)));
}
