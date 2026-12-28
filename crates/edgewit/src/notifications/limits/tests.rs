use rstest::rstest;

use super::*;

/// The limits when the setting `name` is `given` and the others are what OpenSearch has.
fn with(name: &str, given: &str) -> Limits {
    let value = |asked: &str| {
        let default = match asked {
            KINDS_OFFERED => DEFAULT_KINDS,
            TOOLTIPS => "true",
            DENIED => "[]",
            CONNECTION => "5000",
            ANSWER => "50000",
            MAIL => "10000000",
            _ => "160",
        };
        if asked == name { given } else { default }.to_owned()
    };
    Limits::of(value, |asked| {
        serde_json::from_str(&value(asked)).expect("a list")
    })
}

/// `limits` without the types of configurations.
fn numbers(limits: &Limits) -> (Duration, Duration, i64, i64, bool) {
    let Limits {
        connection,
        answer,
        mail,
        headers,
        has_tooltips,
        ..
    } = limits;
    (*connection, *answer, *mail, *headers, *has_tooltips)
}

#[test]
fn the_defaults_are_those_of_opensearch() {
    let (set, default) = (with("", ""), Limits::default());
    assert_eq!(numbers(&set), numbers(&default));
    assert_eq!(set.kinds, default.kinds);
    assert!(set.denied.is_empty() && default.denied.is_empty());
}

#[rstest]
#[case::connection(CONNECTION, "20", (20, 50_000, 10_000_000, 160, true))]
#[case::no_limit_for_a_connection(CONNECTION, "0", (5000, 50_000, 10_000_000, 160, true))]
#[case::below_zero(CONNECTION, "-1", (5000, 50_000, 10_000_000, 160, true))]
#[case::answer(ANSWER, "700", (5000, 700, 10_000_000, 160, true))]
#[case::mail(MAIL, "10000", (5000, 50_000, 10_000, 160, true))]
#[case::headers(HEADERS, "-1", (5000, 50_000, 10_000_000, -1, true))]
#[case::tooltips(TOOLTIPS, "false", (5000, 50_000, 10_000_000, 160, false))]
fn a_setting_changes_its_limit(
    #[case] name: &str,
    #[case] value: &str,
    #[case] (connection, answer, mail, headers, has_tooltips): (u64, u64, i64, i64, bool),
) {
    let time = Duration::from_millis;
    let expected = (time(connection), time(answer), mail, headers, has_tooltips);
    assert_eq!(numbers(&with(name, value)), expected);
}

#[test]
fn only_types_that_edgewit_has_are_offered() {
    let limits = with(KINDS_OFFERED, r#"["webhook", "sns", "slack"]"#);
    assert_eq!(limits.kinds, ["webhook", "slack"]);
}

#[rstest]
#[case::as_long("tt", "xxx", false)]
#[case::longer("tt", "xxxx", true)]
#[case::signs_that_java_counts_twice("tt", "x🦀", false)]
#[case::one_more("tt", "xx🦀", true)]
fn a_mail_counts_its_headers_title_and_text(
    #[case] title: &str,
    #[case] text: &str,
    #[case] expected: bool,
) {
    let limits = Limits {
        mail: 165,
        ..Limits::default()
    };
    assert_eq!(limits.is_too_long(title, text), expected);
}
