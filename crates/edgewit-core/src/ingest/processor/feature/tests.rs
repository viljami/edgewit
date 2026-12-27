//! What `geojson-feature` makes of documents: each as OpenSearch 3.10.1 answered it. The compat test
//! (`feature_processor.rs`) asks it the same list again.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

const LIST: &str = include_str!("features.json");

#[test]
fn features_become_the_documents_that_opensearch_makes_of_them() {
    let list: Value = serde_json::from_str(LIST).unwrap();
    for case in list["ingest"].as_array().unwrap() {
        let (processor, answer) = (&case["processor"], &case["answer"]);
        let reason = answer["error"]["reason"].as_str();
        if answer.get("status").is_some() {
            assert_eq!(Some(refusal(processor).as_str()), reason, "{case}");
            continue;
        }
        let mut source = answer["source"].clone();
        if let Some(routing) = answer["routing"].as_str() {
            source["_routing"] = routing.into();
        }
        let expected = reason.map_or(Ok(source), |why| Err(why.to_owned()));
        assert_eq!(run(processor, &case["doc"]["_source"]), expected, "{case}");
    }
}

/// What Java takes last stays: `a.b` comes before `a`, which replaces what it set, and `a.x` after it. OpenSearch 3.10.1
/// answered these.
#[rstest]
#[case::in_another_bucket("a", "b", None)]
#[case::in_the_same_bucket("name", "b", None)]
#[case::after_the_whole("a", "x", Some(2))]
#[case::in_a_small_table("name", "code", Some(2))]
#[case::in_a_small_table_before("road", "id", None)]
fn properties_are_set_in_the_order_of_a_java_map(
    #[case] whole: &str,
    #[case] part: &str,
    #[case] kept: Option<u64>,
) {
    let geometry = json!({"type": "Point", "coordinates": [1, 2]});
    let properties = json!({whole: {"c": 1}, format!("{whole}.{part}"): 2});
    let source = json!({"type": "Feature", "geometry": geometry, "properties": properties});
    let processor = json!({"geojson-feature": {"field": "at"}});
    let mut expected = json!({"at": geometry, whole: {"c": 1}});
    if let Some(kept) = kept {
        expected[whole][part] = kept.into();
    }
    assert_eq!(run(&processor, &source), Ok(expected));
}
