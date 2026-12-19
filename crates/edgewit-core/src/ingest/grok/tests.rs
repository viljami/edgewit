//! Grok expressions expanded and matched as OpenSearch 3.10.1 does.

use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Grok, builtin};

fn captures(pattern: &str, text: &str) -> Result<Option<Value>, String> {
    let grok = Grok::new(pattern, &builtin(), false)?;
    let fields = grok.captures(text).map_err(|error| error.reason)?;
    Ok(fields.map(|fields| Value::Object(fields.into_iter().collect())))
}

#[test]
fn every_builtin_pattern_compiles() {
    let bank = builtin();
    assert_eq!(bank.len(), 312);
    for name in bank.keys() {
        let compiled = Grok::new(&format!("%{{{name}}}"), &bank, true);
        assert!(compiled.is_ok(), "{name}: {compiled:?}");
    }
}

#[rstest]
#[case("%{IP:ip} %{NUMBER:n:int} %{WORD}", "x 1.2.3.4 42 hello y", json!({"ip": "1.2.3.4", "n": 42}))]
#[case("%{NUMBER:a:float} %{NUMBER:b:double} %{WORD:c:boolean}", "0.1 3 TRUE", json!({"a": 0.1, "b": 3.0, "c": true}))]
#[case("%{WORD:w} %{WORD:w}", "a b", json!({"w": "a"}))]
#[case("%{WORD:w} %{NUMBER:w}", "a 1", json!({"w": ["a", "1"]}))]
#[case("%{WORD:w}|%{NUMBER:w}", "1", json!({"w": "1"}))]
#[case("%{WORD:a}( %{NUMBER:b})?", "x", json!({"a": "x"}))]
#[case("%{WORD:a} (?<b>\\d+)", "x 12", json!({"a": "x", "b": "12"}))]
#[case("^%{WORD:a}$", "x\ny", json!({"a": "x"}))]
#[case("%{NUMBER:a:int:x}", "1", json!({"a": "1"}))]
#[case("%{RUUID:a}", "0123456789abcdef0123456789ABCDEF", json!({"a": "0123456789abcdef0123456789ABCDEF"}))]
#[case("%{COMMONAPACHELOG}", r#"127.0.0.1 - frank [10/Oct/2000:13:55:36 -0700] "GET /a.gif HTTP/1.0" 200 2326"#,
    json!({"clientip": "127.0.0.1", "ident": "-", "auth": "frank", "timestamp": "10/Oct/2000:13:55:36 -0700",
        "verb": "GET", "request": "/a.gif", "httpversion": "1.0", "response": "200", "bytes": "2326"}))]
fn grok_captures_as_opensearch_does(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] expected: Value,
) {
    assert_eq!(captures(pattern, text), Ok(Some(expected)));
}

#[rstest]
#[case("%{IP:x}", "nope")]
// Joni's `\d`, `\w` and `\s` are ASCII.
#[case("(?<x>\\d+)", "\u{663}\u{664}")]
#[case("(?<x>\\w+)", "\u{e4}\u{f6}")]
#[case("%{WORD:x}", "\u{e4}\u{f6}")]
#[case("%{WORD:x}", "a\u{e4}")]
#[case("(?<x>\\s+)", "a\u{a0}b")]
fn a_text_that_does_not_match_captures_nothing(#[case] pattern: &str, #[case] text: &str) {
    assert_eq!(captures(pattern, text), Ok(None));
}

#[rstest]
#[case("%{NUMBER:a:int}", "1.5", "For input string: \"1.5\"")]
#[case("%{INT:a:int}", "99999999999", "For input string: \"99999999999\"")]
#[case("%{DATA:a:float}", "abc", "empty String")]
fn captures_that_do_not_convert_fail(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] reason: &str,
) {
    assert_eq!(captures(pattern, text), Err(reason.to_owned()));
}

#[rstest]
#[case(&[], "%{NOPE:x}", "Unable to find pattern [NOPE] in Grok's pattern dictionary")]
#[case(&[("A", "%{A}")], "%{A:x}", "circular reference in pattern [A][%{A}]")]
#[case(&[("A", "%{B}"), ("B", "%{A}")], "%{A:x}", "circular reference in pattern [B][%{A}] back to pattern [A]")]
#[case(&[("A", "%{B}"), ("B", "%{C}"), ("C", "%{A}")], "%{A:x}",
    "circular reference in pattern [C][%{A}] back to pattern [A] via patterns [B]")]
fn banks_and_references_are_checked(
    #[case] custom: &[(&str, &str)],
    #[case] pattern: &str,
    #[case] reason: &str,
) {
    let mut bank: BTreeMap<String, String> = (*builtin()).clone();
    bank.extend(
        custom
            .iter()
            .map(|(name, pattern)| ((*name).to_owned(), (*pattern).to_owned())),
    );
    assert_eq!(
        Grok::new(pattern, &bank, true).map(|_| ()),
        Err(reason.to_owned())
    );
}
