use rstest::rstest;

use crate::config::tests::load_env;

#[rstest]
#[case::edgewits("EDGEWIT_INDICES__REQUESTS__CACHE__SIZE")]
#[case::opensearchs("indices.requests.cache.size")]
fn its_size_comes_from_the_environment(#[case] name: &str) {
    let data = ("EDGEWIT_DATA_DIR", "/tmp/x");
    let config = load_env(&[data, (name, "4mb")]).expect("valid");
    assert_eq!(config.indices.requests.cache.size, "4mb");

    let error = load_env(&[data, (name, "lots")]).expect_err("no size");
    assert_eq!(
        error.to_string(),
        format!(
            "invalid config: indices.requests.cache.size (from {name}) = \"lots\": must be a percentage of memory, \
             such as 1%, or a size, such as 16mb"
        )
    );
}

#[test]
fn it_is_a_hundredth_of_the_memory() {
    let config = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x")]).expect("valid");
    assert_eq!(config.indices.requests.cache.size, "1%");
}
