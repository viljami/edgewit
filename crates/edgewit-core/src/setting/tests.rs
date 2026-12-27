use rstest::rstest;
use serde_json::{Map, json};

use super::{boolean, flatten, whole};

#[test]
fn settings_have_dotted_names() {
    let mut flat = Map::new();
    flatten(
        "",
        &json!({"a": {"b": 1, "c.d": null, "e": {}}, "f": [2]}),
        &mut flat,
    );
    let expected = json!({"a.b": 1, "a.c.d": null, "a.e": {}, "f": [2]});
    assert_eq!(json!(flat), expected);
}

#[rstest]
#[case::least("2", Ok(2))]
#[case::most("5", Ok(5))]
#[case::less("1", Err("Failed to parse value [1] for setting [n] must be >= 2"))]
#[case::more("6", Err("Failed to parse value [6] for setting [n] must be <= 5"))]
#[case::text("x", Err("Failed to parse value [x] for setting [n]"))]
fn a_whole_number_is_within_its_bounds(#[case] text: &str, #[case] expected: Result<i32, &str>) {
    let read = whole("n", text, 2, 5).map_err(|refused| refused.reason);
    assert_eq!(read, expected.map_err(str::to_owned));
}

#[test]
fn a_flag_is_true_or_false() {
    assert_eq!((boolean("true"), boolean("false")), (Ok(true), Ok(false)));
    let refused = boolean("True").map_err(|refused| refused.reason);
    let reason = "Failed to parse value [True] as only [true] or [false] are allowed.";
    assert_eq!(refused, Err(reason.to_owned()));
}
