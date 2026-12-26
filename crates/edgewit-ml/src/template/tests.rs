use rstest::rstest;

use super::*;

fn values(pairs: &[(&str, &str)]) -> Texts {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[rstest]
#[case::value("a ${parameters.x} b ${parameters.x}", "a 1 b 1")]
#[case::default("${parameters.y:-d}${parameters.x:-d}", "d1")]
#[case::missing("${parameters.y} ${parameters.x}", "${parameters.y} 1")]
#[case::other_prefix("${credential.x}", "${credential.x}")]
#[case::never_closed("${parameters.x} ${parameters.x", "1 ${parameters.x")]
#[case::within_a_value("${parameters.nested}", "<1>")]
#[case::twice_within("${parameters.nested}${parameters.nested}", "<1><1>")]
fn placeholders_are_filled(#[case] text: &str, #[case] filled: &str) {
    let values = values(&[("x", "1"), ("nested", "<${parameters.x}>")]);
    assert_eq!(fill(text, "parameters", &values), Ok(filled.to_owned()));
}

#[test]
fn a_value_that_leads_back_to_itself_is_refused() {
    let values = values(&[("a", "${parameters.b}"), ("b", "${parameters.a}")]);
    let refusal = fill("${parameters.a}", "parameters", &values).unwrap_err();
    assert_eq!(
        refusal.reason,
        "Infinite loop in property interpolation of a"
    );
}

#[test]
fn values_that_grow_without_end_are_refused() {
    let mut texts = values(&[("v0", "0123456789")]);
    for at in 1..12 {
        let value = format!("${{parameters.v{}}}", at - 1).repeat(10);
        texts.insert(format!("v{at}"), value);
    }
    let refusal = fill("${parameters.v11}", "parameters", &texts).unwrap_err();
    assert_eq!(
        refusal.reason,
        "The text of the request has more than 104857600 bytes"
    );
}

#[rstest]
#[case::object(
    r#"{"i": ${parameters.list}, "x": "${parameters.x}"}"#,
    Ok(r#"{"i": ["a"], "x": "1"}"#)
)]
#[case::null(r#"{"y": "${parameters.y:-null}"}"#, Ok(r#"{"y": null}"#))]
#[case::no_null(r#"{"x": "${parameters.x:-null}"}"#, Ok(r#"{"x": "1"}"#))]
#[case::null_among_others(
    r#"{"x": "${parameters.x}", "y": "${parameters.y:-null}", "z": 1}"#,
    Ok(r#"{"x": "1", "y": null, "z": 1}"#)
)]
#[case::lines(
    "{\"a\": 1}\n\n{\"b\": ${parameters.x}}\n",
    Ok("{\"a\": 1}\n\n{\"b\": 1}\n")
)]
#[case::no_json("{\"a\": ${parameters.text}}", Err("Invalid payload: {\"a\": plain}"))]
#[case::half_a_line("{\"a\": 1}\n{", Err("Invalid payload: {\"a\": 1}\n{"))]
#[case::empty("${parameters.none}", Err("Invalid payload: "))]
#[case::not_filled(
    r#"{"y": "${parameters.y}", "z": "${parameters.z}"}"#,
    Err("Some parameter placeholder not filled in payload: y, z")
)]
fn a_body_is_filled_json(#[case] template: &str, #[case] expected: Result<&str, &str>) {
    let values = values(&[
        ("x", "1"),
        ("list", r#"["a"]"#),
        ("text", "plain"),
        ("none", ""),
    ]);
    let filled = body(template, &values).map_err(|refusal| refusal.reason);
    assert_eq!(filled, expected.map(str::to_owned).map_err(str::to_owned));
}

#[rstest]
#[case::text("he said \"hi\"\n", r#"he said \"hi\"\n"#)]
#[case::object(r#"{"a": "b"}"#, r#"{"a": "b"}"#)]
#[case::list(r#"["a"]"#, r#"["a"]"#)]
#[case::quoted(r#""a""#, r#"\"a\""#)]
#[case::number("5", "5")]
fn values_are_escaped_unless_they_are_json(#[case] value: &str, #[case] expected: &str) {
    assert_eq!(escaped(value), expected);
}
