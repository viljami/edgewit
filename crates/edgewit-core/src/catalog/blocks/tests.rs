use rstest::rstest;

use crate::{
    catalog::{Catalog, IndexMeta},
    error::ErrorKind,
    settings::{IndexSettings, Level},
};

#[rstest]
#[case::none_of_them_blocked("a", Level::Write, Some("a"))]
#[case::another_level("*", Level::Read, Some("a,b"))]
#[case::one_of_them_blocked("*", Level::Write, None)]
fn an_expression_resolves_unless_a_block_refuses_the_request(
    #[case] expr: &str,
    #[case] level: Level,
    #[case] names: Option<&str>,
) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    catalog.create(IndexMeta::new("a").unwrap()).unwrap();
    let settings = IndexSettings::parse(&serde_json::json!({"blocks.write": true})).unwrap();
    let blocked = IndexMeta {
        settings,
        ..IndexMeta::new("b").unwrap()
    };
    catalog.create(blocked).unwrap();
    match (catalog.resolve_for(expr, level), names) {
        (Ok(resolved), Some(names)) => assert_eq!(resolved.join(","), names),
        (Err(refused), None) => assert_eq!(refused.kind, ErrorKind::ClusterBlockException),
        (result, _) => panic!("{result:?}"),
    }
}
