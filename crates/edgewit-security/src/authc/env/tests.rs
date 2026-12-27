use rstest::rstest;
use serde_json::json;

use super::*;

fn variables(name: &str) -> Option<String> {
    match name {
        "KEY" => Some("changeme".to_owned()),
        "CODED" => Some("Y2hhbmdlbWU=".to_owned()),
        _ => None,
    }
}

#[rstest]
#[case::none("a ${user.name}", Ok("a ${user.name}"))]
#[case::whole("${env.KEY}", Ok("changeme"))]
#[case::inside("a-${env.KEY}-${env.KEY}", Ok("a-changeme-changeme"))]
#[case::base64("${envbase64.CODED}", Ok("changeme"))]
#[case::default("${env.NONE:-other}", Ok("other"))]
#[case::set_with_default("${env.KEY:-other}", Ok("changeme"))]
#[case::unset("${env.NONE}", Err("the environment variable NONE is not set"))]
#[case::no_base64("${envbase64.KEY!}", Err("the environment variable KEY! is not set"))]
#[case::bcrypt("${envbc.KEY}", Err("${envbc.…} is not supported: use ${env.NAME}"))]
#[case::open("${env.KEY", Err("a variable (${env.NAME}) has no closing brace"))]
fn variables_are_filled(#[case] text: &str, #[case] expected: Result<&str, &str>) {
    let mut value = json!({"a": [text], "n": 1});
    let filled = fill(&mut value, &variables).map(|()| value);
    let expected = expected.map(|text| json!({"a": [text], "n": 1}));
    assert_eq!(filled, expected.map_err(str::to_owned));
}

/// What a variable holds may be a secret of the server, and a refusal goes to whoever asked for the change.
#[test]
fn a_refusal_tells_no_value() {
    let variables = |name: &str| match name {
        "CODED" => Some("Y2hhbmdlbWU=".to_owned()),
        "QUOTED" => Some("a\"b".to_owned()),
        "EMPTY" => Some(String::new()),
        _ => None,
    };
    let refused: Result<(), String> = Told::default().while_reading(&variables, |variables| {
        let mut value = json!([
            "${env.CODED}",
            "${envbase64.CODED}",
            "${env.QUOTED}",
            "${env.EMPTY}"
        ]);
        fill(&mut value, variables)?;
        Err(format!(
            "{value} and {}",
            value[2].as_str().unwrap_or_default()
        ))
    });
    let why = r#"["${CODED}","${CODED}","${QUOTED}",""] and ${QUOTED}"#;
    assert_eq!(refused, Err(why.to_owned()));
}
