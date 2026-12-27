use std::collections::HashMap;

use rstest::rstest;

use super::*;
use crate::log_type;

const RULE: &str = "
title: Failed sign in
id: 25b9c01c-350d-4b95-bed1-836d04a4f324
description: Somebody tried a wrong password
status: experimental
author: ann
date: 2026/01/02
references:
  - https://example.com/rule
tags:
  - attack.t1078
logsource:
  product: linux
detection:
  selection:
    event: failed
    user|contains:
      - root
      - admin
  office:
    ip|cidr: 10.0.0.0/8
  timeframe: 5m
  condition: selection and not office
falsepositives:
  - Forgetful people
level: high
";

fn parse(text: &str) -> Result<Rule, Refused> {
    Rule::parse(text, log_type::fields("linux").expect("a log type"))
}

/// The rule with the detection `part` in YAML, and `condition`.
fn asking(part: &str, condition: &str) -> Rule {
    let (start, _) = RULE.split_once("  selection:").expect("a detection");
    let text = format!("{start}  s: {part}\n  condition: {condition}\nlevel: low\n");
    parse(&text).unwrap_or_else(|refused| panic!("{refused:?}\n{text}"))
}

fn matches(rule: &Rule, source: &Value) -> bool {
    rule.matches(Document {
        source,
        aliases: &HashMap::new(),
    })
}

// As OpenSearch 3.10.1 answers.
#[test]
fn a_rule_is_shown_as_in_opensearch() {
    let rule = parse(RULE).expect("a rule");
    let expected = json!({
        "category": "linux",
        "title": "Failed sign in",
        "log_source": "",
        "description": "Somebody tried a wrong password",
        "tags": [{"value": "attack.t1078"}],
        "references": [{"value": "https://example.com/rule"}],
        "level": "high",
        "false_positives": [{"value": "Forgetful people"}],
        "author": "ann",
        "status": "experimental",
        "last_update_time": "2026-01-02T00:00:00.000Z",
        "rule": RULE,
    });
    assert_eq!(rule.render("linux", RULE), expected);
    let source = rule.source("linux", RULE);
    let query = r#"((NOT ip: "10.0.0.0/8" AND _exists_: ip))"#;
    let query =
        format!(r#"((event: "failed") AND ((user: *root*) OR (user: *admin*))) AND {query}"#);
    assert_eq!(source["queries"], json!([{"value": query}]));
    let fields = json!([{"value": "event"}, {"value": "ip"}, {"value": "user"}]);
    assert_eq!(source["query_field_names"], fields);
}

#[rstest]
#[case::it(json!({"event": "failed", "user": "root", "ip": "192.0.2.7"}), true)]
#[case::other_user(json!({"event": "failed", "user": "ann", "ip": "192.0.2.7"}), false)]
#[case::other_event(json!({"event": "ok", "user": "root", "ip": "192.0.2.7"}), false)]
#[case::office(json!({"event": "failed", "user": "root", "ip": "10.1.2.3"}), false)]
// As in OpenSearch: nobody knows whether that was the office.
#[case::no_address(json!({"event": "failed", "user": "root"}), false)]
fn documents(#[case] source: Value, #[case] expected: bool) {
    assert_eq!(matches(&parse(RULE).expect("a rule"), &source), expected);
}

// The documents that OpenSearch 3.10.1 finds, but for what it cannot ask: `gt`, and `not` in `not`.
#[rstest]
#[case::list("{kw: [nobody, root]}", "s", true)]
#[case::other_case("{kw: ROOT}", "s", false)]
#[case::all("{msg|contains|all: [Big, World]}", "s", true)]
#[case::all_but_one("{msg|contains|all: [Big, Small]}", "s", false)]
#[case::regex(r"{kw|re: 'ro+t'}", "s", true)]
#[case::regex_backslash(r"{n|re: '\d'}", "s", true)]
#[case::nested("{o.p: deep}", "s", true)]
#[case::missing("{gone: null}", "s", true)]
#[case::missing_but_there("{kw: null}", "s", false)]
#[case::no_values("{gone: []}", "s", true)]
#[case::there("{kw: null}", "not s", true)]
#[case::not_other("{kw: other}", "not s", true)]
#[case::not_missing("{gone: x}", "not s", false)]
#[case::not_not("{kw: root}", "not (not s)", true)]
#[case::not_not_other("{kw: other}", "not (not s)", false)]
#[case::word("[Hello Big World]", "s", true)]
#[case::part_of_a_value("[Big]", "s", false)]
#[case::word_inside("['*Big*']", "s", true)]
#[case::not_a_word("['*Small*']", "not s", true)]
#[case::one_word("Hello Big World", "s", true)]
#[case::number("[5]", "s", true)]
#[case::sets("[{kw: other}, {n: 5}]", "s", true)]
#[case::no_set("[{kw: other}, {n: 6}]", "s", false)]
#[case::set_or_word("[{kw: other}, root]", "s", true)]
#[case::greater("{n|gt: 4}", "s", true)]
#[case::second_condition("{kw: root}", "[not s, s]", true)]
fn detections(#[case] part: &str, #[case] condition: &str, #[case] expected: bool) {
    let source = json!({"msg": "Hello Big World", "kw": "root", "n": 5, "o": {"p": "deep"}});
    assert_eq!(matches(&asking(part, condition), &source), expected);
}

#[rstest]
#[case::as_in_the_rule(json!({"CommandLine": "nc"}), true)]
#[case::as_in_the_schema(json!({"process": {"command_line": "nc"}}), true)]
#[case::other(json!({"cmd": "nc"}), false)]
fn fields_have_two_names(#[case] source: Value, #[case] expected: bool) {
    let rule = asking("{CommandLine: nc}", "s");
    assert_eq!(rule.queries(), [r#"process.command_line: "nc""#]);
    assert_eq!(matches(&rule, &source), expected);
}

// What OpenSearch 3.10.1 shows.
#[rstest]
#[case::number("{n: 5}", "n: 5")]
#[case::flag("{b: true}", "b: true")]
#[case::missing("{gone: null}", "gone: (NOT [* TO *])")]
#[case::regex("{kw|re: 'ro+t'}", "kw: /ro+t/")]
#[case::greater("{n|gt: 4}", "n: >4")]
#[case::at_least("{n|gte: 4}", "n: >=4")]
#[case::less("{n|lt: 4}", "n: <4")]
#[case::at_most("{n|lte: 4}", "n: <=4")]
#[case::number_anywhere("[foo bar, 3, 'a*b']", r#"("foo_ws_bar") OR ("3") OR (a*b)"#)]
#[case::dashes("{c|windash|contains: ' -a'}", r"(c: *_ws_\-a*) OR (c: *_ws_\/a*)")]
fn queries(#[case] part: &str, #[case] expected: &str) {
    assert_eq!(asking(part, "s").queries(), [expected]);
}

#[test]
fn all_faults_are_told_at_once() {
    let text = RULE.replace("level: high", "level: bad");
    let text = text.replace("id: 25b9c01c-350d-4b95-bed1-836d04a4f324\n", "");
    let expected = "{\"SigmaIdentifierError\":\"Sigma rule identifier cannot be null\",\
                    \"SigmaLevelError\":\"Value of level not correct\"}";
    assert_eq!(parse(&text).expect_err("a refusal").reason(), expected);
}

#[rstest]
#[case::id("id: 25b9c01c-", "id: x", "must be an UUID")]
#[case::id_not_hex("id: 25b9c01c", "id: 25b9c01g", "must be an UUID")]
#[case::title("title: Failed sign in", "x: y", "title cannot be null")]
#[case::author("author: ann", "author:", "author cannot be null")]
#[case::description("description: S", "x: S", "description cannot be null")]
#[case::status("experimental", "new", "Value of status not correct")]
#[case::no_date("date: 2026/01/02", "x: y", "date cannot be null")]
#[case::date("2026/01/02", "2026/13/02", "Rule date 2026/13/02 is invalid")]
#[case::longer_date("2026/01/02", "2026/01/02/03", "is invalid")]
#[case::source("logsource:\n  product: linux", "x: y", "must have a log source")]
#[case::no_detection("detection:", "x:", "must have a detection definitions")]
#[case::no_condition("condition:", "x:", "at least one condition")]
#[case::modifier("contains", "exists", "Unknown modifier exists")]
#[case::empty_part("office:\n    ip|cidr: 10.0.0.0/8", "office: {}", "Detection is empty")]
#[case::null_part("office:\n    ip|cidr: 10.0.0.0/8", "office:", "Detection is empty")]
#[case::empty_list("office:\n    ip|cidr: 10.0.0.0/8", "office: []", "Detection is empty")]
#[case::null_word(
    "office:\n    ip|cidr: 10.0.0.0/8",
    "office: [null]",
    "must be bound to a field"
)]
#[case::object("event: failed", "event: {a: b}", "Unexpected Values")]
#[case::regex("ip|cidr: 10.0.0.0/8", "ip|re: '('", "is invalid")]
#[case::yaml("title:", "title: [", "not valid YAML")]
fn refusals(#[case] from: &str, #[case] to: &str, #[case] reason: &str) {
    let refused = parse(&RULE.replace(from, to)).expect_err("a refusal");
    assert!(refused.reason().contains(reason), "{refused:?}");
}

#[rstest]
#[case::empty("")]
#[case::text("x")]
fn no_mapping(#[case] text: &str) {
    let refused = parse(text).expect_err("a refusal");
    assert!(refused.reason().contains("must be a YAML mapping"));
}

#[rstest]
#[case::longest(256, true)]
#[case::longer(257, false)]
fn titles(#[case] length: usize, #[case] fits: bool) {
    let text = RULE.replace("Failed sign in", &"é".repeat(length));
    assert_eq!(parse(&text).is_ok(), fits);
}

#[test]
fn dashes_in_a_date_and_one_tag() {
    let text = RULE.replace("2026/01/02", "'2026-01-02'");
    let text = text.replace("tags:\n  - attack.t1078", "tags: attack.t1078");
    let rule = parse(&text).expect("a rule");
    let shown = rule.render("linux", &text);
    assert_eq!(shown["last_update_time"], "2026-01-02T00:00:00.000Z");
    assert_eq!(rule.tags, ["attack.t1078"]);
}
