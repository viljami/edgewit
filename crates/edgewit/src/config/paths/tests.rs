use std::path::Path;

use rstest::rstest;

use crate::config::tests::load_env;

#[rstest]
#[case::ours("EDGEWIT_PATH__ANALYSIS")]
#[case::theirs("path.analysis")]
fn the_directory_of_analyzers_comes_from_the_environment(#[case] var: &str) {
    let given = load_env(&[("EDGEWIT_DATA_DIR", "/d"), (var, "/words")]).unwrap();
    assert_eq!(given.analysis_dir(), Path::new("/words"));
    let none = load_env(&[("EDGEWIT_DATA_DIR", "/d")]).unwrap();
    assert_eq!(none.analysis_dir(), Path::new("/d/analysis"));
}
