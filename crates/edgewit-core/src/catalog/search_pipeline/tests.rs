use rstest::rstest;
use serde_json::json;

use super::*;
use crate::settings::IndexSettings;

/// The compat tests (`search_pipelines.rs`) have what OpenSearch does with the default of one index and of two.
#[rstest]
#[case::of_one("a", Some("p"))]
#[case::none("c", None)]
#[case::two_that_agree("a,b", Some("p"))]
#[case::one_without("a,c", Some("p"))]
#[case::two_that_differ("a,d", None)]
#[case::no_pipeline("e", None)]
#[case::one_with_no_pipeline("a,e", None)]
#[case::every_index("*", None)]
#[case::missing("a,x", None)]
fn indices_agree_on_a_pipeline(#[case] expr: &str, #[case] expected: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    for (name, pipeline) in [
        ("a", Some("p")),
        ("b", Some("p")),
        ("c", None),
        ("d", Some("q")),
        ("e", Some(NONE)),
    ] {
        let mut meta = IndexMeta::new(name).unwrap();
        meta.settings =
            IndexSettings::parse(&json!({"index.search.default_pipeline": pipeline})).unwrap();
        catalog.create(meta).unwrap();
    }
    assert_eq!(catalog.default_search_pipeline(expr).as_deref(), expected);
}
