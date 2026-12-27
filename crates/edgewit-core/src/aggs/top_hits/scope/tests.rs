use rstest::rstest;

use super::*;

fn term(field: &str) -> Value {
    json!({"term": {field: 1}})
}

fn inside(path: &str, query: &Value) -> Value {
    json!({"nested": {"path": path, "query": query, "score_mode": "none", "ignore_unmapped": true}})
}

fn documents() -> Scope<Value> {
    Scope::default().with(term("k"))
}

#[test]
fn documents_match_every_condition() {
    let scope = documents().with(term("n"));
    assert_eq!(scope.conditions(), [term("k"), term("n")]);
    assert!(scope.levels().is_empty());
}

#[test]
fn objects_match_what_was_said_of_them() {
    let scope = documents().enter("r").with(term("r.a")).with(term("r.b"));
    let level = &scope.levels()[0];
    let both = json!({"bool": {"filter": [term("r.a"), term("r.b")]}});
    assert_eq!((level.path.as_str(), level.query()), ("r", both.clone()));
    assert_eq!(scope.conditions(), [term("k"), inside("r", &both)]);
}

#[test]
fn every_object_matches_nothing_said() {
    let every = json!({"match_all": {}});
    assert_eq!(
        documents().enter("r").conditions(),
        [term("k"), inside("r", &every)]
    );
}

/// From the objects at `r.v`, reached through those at `r` or past them.
#[rstest]
#[case::to_documents(true, None, vec![], vec![inside("r", &json!({"bool": {"filter": [term("r.a"), inside("r.v", &term("r.v.b"))]}}))])]
#[case::one_up(true, Some("r"), vec![("r", json!({"bool": {"filter": [term("r.a"), inside("r.v", &term("r.v.b"))]}}))], vec![])]
#[case::nowhere(true, Some("r.v"), vec![("r", term("r.a")), ("r.v", term("r.v.b"))], vec![])]
#[case::passed_by(false, Some("r"), vec![("r", inside("r.v", &term("r.v.b")))], vec![])]
fn the_way_back(
    #[case] is_step: bool,
    #[case] to: Option<&str>,
    #[case] levels: Vec<(&str, Value)>,
    #[case] conditions: Vec<Value>,
) {
    let mut scope = Scope::<Value>::default();
    if is_step {
        scope = scope.enter("r").with(term("r.a"));
    }
    let scope = scope.enter("r.v").with(term("r.v.b")).leave(to);
    let found: Vec<_> = scope
        .levels()
        .iter()
        .map(|level| (level.path.as_str(), level.query()))
        .collect();
    assert_eq!(found, levels);
    assert_eq!(scope.documents, conditions);
}

#[test]
fn hits_show_inside_those_they_are_in() {
    let scope = documents()
        .enter("r")
        .with(term("r.a"))
        .enter("r.v")
        .with(term("r.v.b"));
    let shown = scope.showing(json!({"size": 3}), || json!({}));
    let mut within = inside("r.v", &term("r.v.b"));
    within["nested"]["inner_hits"] = json!({"size": 3});
    let mut around = inside("r", &json!({"bool": {"filter": [term("r.a"), within]}}));
    around["nested"]["inner_hits"] = json!({});
    assert_eq!(shown, [term("k"), around]);
}

#[test]
fn a_query_is_built_as_it_is_said() {
    let parse = |dsl: &Value| {
        let node = crate::json_tree::parse(&dsl.to_string()).unwrap();
        crate::search::query::parse(&node).unwrap()
    };
    let of = |field: &str| parse(&term(field));
    let built = Scope::default()
        .with(of("k"))
        .enter("r")
        .with(of("r.a"))
        .with(of("r.b"));
    let said = documents().enter("r").with(term("r.a")).with(term("r.b"));
    let said: Vec<Query> = said.conditions().iter().map(parse).collect();
    assert_eq!(built.conditions(), said);
}

#[test]
fn only_objects_and_back_are_a_way() {
    let scope = documents();
    let to = |kind| scope.to(&kind);
    assert_eq!(to(AggKind::Nested("r".to_owned())), Some(scope.enter("r")));
    assert_eq!(to(AggKind::ReverseNested(None)), Some(scope.clone()));
    assert_eq!(to(AggKind::Missing), None);
}
