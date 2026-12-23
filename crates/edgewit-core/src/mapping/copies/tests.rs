use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    document::{self, Rules},
    fields,
    mapping::{MappingUpdate, Mappings},
};

fn mappings(properties: &Value) -> Mappings {
    Mappings::parse(&json!({ "properties": properties })).unwrap()
}

fn copied(properties: &Value, document: &Value) -> Value {
    let document = document.as_object().unwrap();
    let copied = mappings(properties).with_copies(document).into_owned();
    copied.into()
}

#[rstest]
#[case::one(json!({"a": 1}), json!({"a": 1, "z": 1}))]
#[case::each_of_a_list(json!({"a": [1, [2, null]]}), json!({"a": [1, [2, null]], "z": [1, 2, null]}))]
#[case::beside_one(json!({"a": 1, "z": "own"}), json!({"a": 1, "z": ["own", 1], "end": "own"}))]
#[case::beside_a_list(json!({"a": 1, "z": ["own"]}), json!({"a": 1, "z": ["own", 1], "end": "own"}))]
#[case::from_an_object(json!({"o": [{"b": 1}, {"b": 2}]}), json!({"o": [{"b": 1}, {"b": 2}], "o.c": [1, 2]}))]
#[case::dotted(json!({"o.b": 1}), json!({"o.b": 1, "o.c": 1}))]
#[case::not_further(json!({"z": 1}), json!({"z": 1, "end": 1}))]
#[case::switched_off(json!({"off": {"b": 1}}), json!({"off": {"b": 1}}))]
#[case::nothing(json!({"a": [], "other": 1}), json!({"a": [], "other": 1}))]
#[case::point(json!({"p": [1, 2], "points": [3, 4]}), json!({"p": [1, 2], "points": [[3, 4], [1, 2]]}))]
fn values_are_added_to_the_document(#[case] document: Value, #[case] with_copies: Value) {
    let properties = json!({
        "a": {"type": "keyword", "copy_to": "z"},
        "z": {"type": "keyword", "copy_to": "end"},
        "o": {"properties": {"b": {"type": "keyword", "copy_to": "o.c"}}},
        "off": {"enabled": false, "properties": {"b": {"type": "keyword", "copy_to": "z"}}},
        "p": {"type": "geo_point", "copy_to": "points"},
        "points": {"type": "geo_point"},
    });
    assert_eq!(copied(&properties, &document), with_copies);
}

/// The fields of a `nested` object that is in another one.
fn nested() -> Value {
    json!({
        "all": {"type": "keyword"},
        "n": {"type": "nested", "properties": {
            "names": {"type": "keyword"},
            "o": {"properties": {"a": {"type": "keyword", "copy_to": ["n.names", "all"]}}},
            "m": {"type": "nested", "properties": {
                "a": {"type": "keyword", "copy_to": ["n.m.b", "n.names", "all"]},
                "b": {"type": "keyword"},
            }},
        }},
    })
}

#[test]
fn copies_go_to_the_nested_object_that_has_their_field() {
    let document = json!({"n": [{"o": {"a": "x"}}, {"m": [{"a": "y"}, {"a": "z"}]}]});

    assert_eq!(
        copied(&nested(), &document),
        json!({
            "all": ["x", "y", "z"],
            "n": [
                {"o": {"a": "x"}, "names": "x"},
                {"m": [{"a": "y", "b": "y"}, {"a": "z", "b": "z"}], "names": ["y", "z"]},
            ],
        })
    );
}

/// A nested query reads its object alone: a copy to a field outside is not there.
#[test]
fn an_object_has_the_copies_that_stay_in_it() {
    let mappings = mappings(&nested());
    let object = json!({"o": {"a": "x"}, "m": {"a": "y"}});

    let mut paths: Vec<String> = fields::of_object(&mappings, "n", &object, &[])
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    paths.sort_unstable();

    assert_eq!(paths, ["n.m.a", "n.m.b", "n.names", "n.names", "n.o.a"]);
}

#[rstest]
#[case::same_object("n.o.a", "n.names", None)]
#[case::outer_object("n.m.a", "n.names", None)]
#[case::document("n.m.a", "all", None)]
#[case::field_to_come("n.m.a", "new", None)]
#[case::inner_object("n.o.a", "n.m.b", Some("nested object [n] to [n.m]"))]
#[case::from_outside("all", "n.names", Some("nested object [null] to [n]"))]
#[case::same_start("n.m.a", "nn.b", Some("nested object [n.m] to [nn]"))]
fn copies_reach_the_objects_around_them(
    #[case] from: &str,
    #[case] to: &str,
    #[case] refused: Option<&str>,
) {
    let mut properties = nested();
    properties["nn"] = json!({"type": "nested", "properties": {"b": {"type": "keyword"}}});
    let pointer = format!("/{}", from.replace('.', "/properties/"));
    properties.pointer_mut(&pointer).unwrap()["copy_to"] = to.into();

    let checked = mappings(&properties).check_copies();

    match refused {
        None => assert_eq!(checked, Ok(())),
        Some(end) => {
            let reason = checked.unwrap_err().reason;
            assert!(reason.ends_with(end), "{reason}");
        }
    }
}

#[test]
fn an_update_cannot_make_a_copy_that_is_refused() {
    let mut mappings = mappings(&json!({"o": {"properties": {"a": {"type": "keyword"}}}}));
    let update = json!({"properties": {"b": {"type": "keyword", "copy_to": "o"}}});

    let error = mappings
        .merge(&MappingUpdate::parse(&update).unwrap())
        .unwrap_err();

    assert_eq!(
        error.reason,
        "Cannot copy to field [o] since it is mapped as an object"
    );
}

/// OpenSearch refuses the document for it, with an error about its own code.
#[test]
fn a_null_adds_no_field() {
    let mappings = mappings(&json!({"a": {"type": "keyword", "copy_to": "new"}}));
    let document = json!({"a": null});

    let added = mappings.dynamic_fields(document.as_object().unwrap());

    assert_eq!(added, Ok(None));
}

#[rstest]
#[case::copied(json!({"a": "x"}), "Cannot copy to a field alias [l].")]
#[case::written(json!({"l": "x"}), "Cannot write to a field alias [l].")]
#[case::both(json!({"a": "x", "l": "x"}), "Cannot write to a field alias [l].")]
fn an_alias_takes_no_copy(#[case] document: Value, #[case] cause: &str) {
    let mut meta = crate::catalog::IndexMeta::new("copies").unwrap();
    meta.mappings = mappings(&json!({
        "a": {"type": "keyword", "copy_to": "l"},
        "l": {"type": "alias", "path": "b"},
        "b": {"type": "keyword"},
    }));

    let refused = document::check(&Rules::of(&meta), "1", document.as_object().unwrap());

    let error = refused.unwrap_err();
    assert_eq!(error.reason, "failed to parse");
    let shown = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(shown.reason, cause);
}

#[rstest]
#[case::text(json!({"type": "text", "fields": {"raw": {"type": "keyword"}}}))]
#[case::number(json!({"type": "long", "fields": {"raw": {"type": "keyword"}}}))]
fn a_multi_field_takes_no_copy(#[case] field: Value) {
    let mappings = mappings(&json!({"f": field, "a": {"type": "keyword", "copy_to": "f.raw"}}));
    assert_eq!(
        mappings.check_copies().unwrap_err().reason,
        "[copy_to] may not be used to copy to a multi-field: [f.raw]"
    );
}

/// Coordinates stay together, also in a field with multi-fields.
#[test]
fn a_point_is_copied_whole() {
    let properties = json!({
        "p": {"type": "geo_point", "copy_to": "all", "fields": {"hash": {"type": "keyword"}}},
        "all": {"type": "geo_point"},
    });
    let document = json!({"p": [[1, 2], [3, 4]]});
    assert_eq!(copied(&properties, &document)["all"], document["p"]);
}
