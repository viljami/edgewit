use rstest::rstest;

use super::Grok;

fn found(pattern: &str, text: &str) -> Vec<(String, String)> {
    let grok = Grok::read(pattern).unwrap_or_else(|error| panic!("{error:?}"));
    grok.names().into_iter().zip(grok.values(text)).collect()
}

#[rstest]
#[case::named("%{WORD:verb} %{NOTSPACE:path}", &[("verb", "GET"), ("path", "/a")])]
#[case::called_as_its_pattern("%{WORD} /", &[("WORD", "GET")])]
#[case::unwanted("%{WORD:UNWANTED} %{NOTSPACE:path}", &[("path", "/a")])]
#[case::the_first_of_a_name("%{WORD:a} /%{WORD:a}", &[("a", "GET")])]
#[case::defined_here("%{TWO:two=[A-Z][A-Z]}", &[("two", "GE")])]
#[case::nowhere("%{INT:n}", &[("n", ""), ])]
#[case::text_only("GET", &[])]
fn a_pattern_gives_fields(#[case] pattern: &str, #[case] expected: &[(&str, &str)]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();

    assert_eq!(found(pattern, "GET /a"), expected);
}

#[test]
fn a_log_line_gives_the_fields_of_the_patterns_inside() {
    let line = r#"127.0.0.1 - bob [10/Oct/2000:13:55:36 -0700] "GET /a HTTP/1.0" 200 23"#;
    let fields = found("%{COMMONAPACHELOG}", line);
    let value = |name: &str| {
        let field = fields.iter().find(|(known, _)| known == name);
        field.map(|(_, value)| value.as_str())
    };

    assert_eq!(value("clientip"), Some("127.0.0.1"));
    assert_eq!(value("auth"), Some("bob"));
    assert_eq!(value("MONTH"), Some("Oct"));
    assert_eq!(value("rawrequest"), Some(""));
    assert_eq!(value("bytes"), Some("23"));
}

#[test]
fn every_pattern_compiles() {
    let bad: Vec<_> = super::PATTERNS
        .keys()
        .filter_map(|name| Some((name, Grok::read(&format!("%{{{name}}}")).err()?.details)))
        .collect();

    assert!(bad.is_empty(), "{bad:?}");
}

#[rstest]
#[case::unknown("%{NOPE}", "No definition for key 'NOPE' found, aborting")]
#[case::blank(" ", "{pattern} should not be empty or null")]
fn bad_patterns_are_refused(#[case] pattern: &str, #[case] details: &str) {
    let refused = Grok::read(pattern)
        .map(|_| ())
        .map_err(|error| error.details);

    assert_eq!(refused, Err(details.to_owned()));
}

#[test]
fn a_pattern_that_is_too_long_is_refused() {
    let long = format!("%{{WORD}}{}", "x".repeat(super::LONGEST));

    assert!(Grok::read(&long).is_err_and(|error| error.details.starts_with("Deep recursion")));
}

#[test]
fn a_pattern_with_too_many_parts_is_refused() {
    let pattern = "%{WORD}".repeat(super::MOST + 1);
    let refused = Grok::read(&pattern)
        .map(|_| ())
        .map_err(|error| error.details);

    assert_eq!(
        refused,
        Err(format!("Deep recursion pattern compilation of {pattern}"))
    );
}
