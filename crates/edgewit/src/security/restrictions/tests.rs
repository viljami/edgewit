//! Which indices a role's restrictions reach, and what a search of them refuses.

use edgewit_core::alias::Alias;
use edgewit_security::{Security, password::Policy};
use rstest::rstest;
use serde_json::json;

use super::*;

/// A reader whose only role restricts the documents of the indices and aliases that match `pattern`.
fn restricted_on(pattern: &str) -> Reader {
    let mut security = edgewit_security::SecurityConfig::default();
    let role = json!({"index_permissions": [{
        "index_patterns": [pattern],
        "dls": r#"{"term": {"owner": "kirk"}}"#,
        "allowed_actions": ["*"]
    }]});
    security.roles.insert(
        "own".to_owned(),
        serde_json::from_value(role).expect("role"),
    );
    let user = User {
        name: "kirk".to_owned(),
        backend_roles: Vec::new(),
        attributes: std::collections::BTreeMap::new(),
        security_roles: vec!["own".to_owned()],
    };
    let security = Security::new(security, Policy::default());
    Reader::of(Arc::new(security.subject(&security.config(), user, None)))
}

/// The index `people-1` with the alias `people`.
fn people() -> IndexMeta {
    let mut meta = IndexMeta::new("people-1").expect("meta");
    meta.aliases.insert("people".to_owned(), Alias::default());
    meta
}

#[rstest]
#[case::by_name("people-1", true)]
#[case::by_alias("people", true)]
#[case::other_index("secrets", false)]
fn a_role_restricts_an_index_by_its_name_and_by_its_alias(
    #[case] pattern: &str,
    #[case] restricted: bool,
) {
    let restriction = restricted_on(pattern)
        .restriction(&people())
        .expect("parses");

    assert_eq!(restriction.is_some(), restricted);
}

#[rstest]
#[case::restricted_rollup("people-1", true, true)]
#[case::rollup_of_others("secrets", true, false)]
#[case::restricted_index("people-1", false, false)]
fn a_restricted_rollup_index_is_not_searched(
    #[case] pattern: &str,
    #[case] rollup: bool,
    #[case] refused: bool,
) {
    let dir = tempfile::tempdir().expect("dir");
    let catalog = Arc::new(Catalog::open(dir.path()).expect("catalog"));
    let engine = Engine::new(Arc::clone(&catalog), dir.path(), 15 << 20);
    engine.recover().expect("recovered");
    let mut meta = people();
    meta.settings.rollup_index = rollup;
    engine.create_index(&meta).expect("created");
    let reader = restricted_on(pattern);

    for answer in [
        targets(&engine, &reader, "people").map(|_| ()),
        targets_to_show(&engine, &reader, "people").map(|_| ()),
    ] {
        let reason = answer.err().map(|err| err.reason);
        let expected = refused.then(|| {
            "a search of rollup index [people-1] is not supported by Edgewit yet for a user whose roles restrict \
             documents or fields (dls, fls, masked_fields)"
                .to_owned()
        });
        assert_eq!(reason, expected);
    }
}
