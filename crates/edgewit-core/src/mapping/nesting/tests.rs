use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::mapping::{MappingUpdate, Mappings};

fn nested(params: &[&str], fields: &Value) -> Value {
    let mut field = json!({"type": "nested", "properties": fields});
    for param in params {
        field[*param] = true.into();
    }
    field
}

const PARENT: &str = "include_in_parent";
const ROOT: &str = "include_in_root";

#[fixture]
fn mappings() -> Mappings {
    let k = json!({"type": "keyword"});
    let b = json!({"k": k, "c": nested(&[PARENT], &json!({"k": k})), "d": nested(&[ROOT], &json!({"k": k}))});
    Mappings::parse(&json!({"properties": {
        "k": k,
        "a": nested(&[], &json!({"k": k, "o": {"properties": {"b": nested(&[PARENT], &b)}}})),
        "m": nested(&[ROOT], &json!({"b": nested(&[PARENT], &json!({"k": k})), "e": nested(&[], &json!({"k": k}))})),
        "p": nested(&[PARENT], &json!({"b": nested(&[PARENT], &json!({"k": k}))})),
    }}))
    .unwrap()
}

#[rstest]
#[case::own("k", &[""])]
#[case::metadata("_id", &[""])]
#[case::unmapped("zz.k", &[""])]
#[case::objects("a.k", &["a"])]
#[case::to_the_parent("a.o.b.k", &["a", "a.o.b"])]
#[case::two_up("a.o.b.c.k", &["a", "a.o.b", "a.o.b.c"])]
#[case::to_the_root("a.o.b.d.k", &["", "a.o.b.d"])]
#[case::to_the_root_by_the_parent("m.b.k", &["", "m", "m.b"])]
#[case::not_at_all("m.e.k", &["m.e"])]
#[case::parent_by_parent("p.b.k", &["", "p", "p.b"])]
#[case::the_object_itself("a", &[""])]
fn a_field_is_held_by(mappings: Mappings, #[case] path: &str, #[case] scopes: &[&str]) {
    let all = [
        "", "a", "a.o.b", "a.o.b.c", "a.o.b.d", "m", "m.b", "m.e", "p", "p.b",
    ];
    let held: Vec<&str> = all
        .into_iter()
        .filter(|scope| mappings.holds(scope, path))
        .collect();
    assert_eq!(held, scopes);
}

#[rstest]
#[case::nested(nested(&[], &json!({})), true)]
#[case::object(json!({"properties": {}}), false)]
fn has_nested(#[case] field: Value, #[case] has: bool) {
    let mappings =
        Mappings::parse(&json!({"properties": {"o": {"properties": {"f": field}}}})).unwrap();
    assert_eq!(mappings.has_nested(), has);
}

#[rstest]
#[case::same(nested(&[PARENT], &json!({})), nested(&[PARENT], &json!({})), None)]
#[case::new(json!({"type": "keyword"}), nested(&[PARENT], &json!({})), None)]
#[case::parent(nested(&[], &json!({})), nested(&[PARENT], &json!({})), Some("the [include_in_parent] parameter can't be updated on a nested object mapping"))]
#[case::no_root(nested(&[ROOT], &json!({})), nested(&[], &json!({})), Some("the [include_in_root] parameter can't be updated on a nested object mapping"))]
#[case::nested(json!({"properties": {}}), nested(&[], &json!({})), Some("cannot change object mapping from non-nested to nested"))]
#[case::not_nested(nested(&[], &json!({})), json!({"properties": {}}), Some("cannot change object mapping from nested to non-nested"))]
fn an_update_changes_none(#[case] from: Value, #[case] to: Value, #[case] reason: Option<&str>) {
    let deep = |field: &Value| json!({"properties": {"o": {"properties": {"f": field}}}});
    let mappings = Mappings::parse(&deep(&from)).unwrap();
    let update = MappingUpdate::from_body(deep(&to).to_string().as_bytes()).unwrap();
    let refused = mappings.check_nesting(&update).err();
    assert_eq!(refused.map(|error| error.reason).as_deref(), reason);
}

#[rstest]
#[case::text(json!("maybe"))]
#[case::on(json!(true))]
fn an_ordinary_object_takes_no_include(#[case] value: Value) {
    let field = json!({"include_in_parent": value, "properties": {}});
    let mappings = Mappings::parse(&json!({"properties": {"o": field}})).unwrap();
    let plain = Mappings::parse(&json!({"properties": {"o": {"properties": {}}}})).unwrap();
    assert_eq!(mappings, plain);
}
