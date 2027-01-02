use rstest::rstest;

use super::{encoded, with_query};

#[rstest]
#[case::plain("pump_pressure-1.5~", "pump_pressure-1.5~")]
#[case::letters("a b/{c=\"ä\"}", "a%20b%2F%7Bc%3D%22%C3%A4%22%7D")]
fn a_part_of_a_url_hides_nothing(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(encoded(text), expected);
}

#[test]
fn a_path_has_its_pairs_behind_it() {
    assert_eq!(with_query::<&str, &str>("/api", &[]), "/api");
    assert_eq!(
        with_query("/api", &[("match[]", "a"), ("match[]", "b&c")]),
        "/api?match%5B%5D=a&match%5B%5D=b%26c"
    );
}
