use rstest::rstest;
use serde_json::json;

use super::*;

fn ctx() -> Value {
    json!({
        "results": [{
            "hits": {"total": {"value": 12, "relation": "eq"}, "hits": [{"_source": {"level": "error", "tags": ["a", "b"]}}]},
            "aggregations": {
                "avg_cpu": {"value": 91.5},
                "none": {"value": null},
                "hosts": {"buckets": [{"key": "a", "doc_count": 3}, {"key": "b", "doc_count": 1}]},
                "empty": {"buckets": []},
            },
        }],
        "monitor": {"name": "disk", "enabled": true},
        "trigger": {"severity": "1"},
        "error": null,
    })
}

#[rstest]
#[case::hits("ctx.results[0].hits.total.value > 10", true)]
#[case::hits_returned("return ctx.results[0].hits.total.value > 12;", false)]
#[case::brackets("ctx['results'][0]['hits'][\"total\"].value == 12", true)]
#[case::from_the_end("ctx.results[-1].hits.total.value == 12", true)]
#[case::get("ctx.results.get(0).get('hits').total.value == 12", true)]
#[case::average("ctx.results[0].aggregations.avg_cpu.value >= 90", true)]
#[case::there("ctx.results[0].aggregations.avg_cpu != null", true)]
#[case::not_there("ctx.results[0].aggregations.other != null", false)]
#[case::guarded(
    "ctx.results[0].aggregations.none.value != null && ctx.results[0].aggregations.none.value > 1",
    false
)]
#[case::safe_navigation("ctx.results[0]?.aggregations?.other?.value == null", true)]
#[case::size("ctx.results[0].aggregations.hosts.buckets.size() == 2", true)]
#[case::length("ctx.results[0].aggregations.hosts.buckets.length > 2", false)]
#[case::text_length("ctx.monitor.name.length() == 4", true)]
#[case::empty("ctx.results[0].aggregations.empty.buckets.isEmpty()", true)]
#[case::not_empty("!ctx.results[0].aggregations.hosts.buckets.isEmpty()", true)]
#[case::in_a_bucket("ctx.results[0].aggregations.hosts.buckets[1].doc_count == 1", true)]
#[case::text("ctx.results[0].hits.hits[0]._source.level == 'error'", true)]
#[case::other_text("ctx.trigger.severity != \"1\"", false)]
#[case::equals("ctx.results[0].hits.hits[0]._source.level.equals('warn')", false)]
#[case::contains_key("ctx.results[0].containsKey('aggregations')", true)]
#[case::contains("ctx.results[0].hits.hits[0]._source.tags.contains('c')", false)]
#[case::contains_an_entry("ctx.results[0].hits.hits[0]._source.tags.contains('b')", true)]
#[case::size_of_an_object("ctx.results[0].hits.total.size() == 2", true)]
#[case::contains_text("ctx.monitor.name.contains('is')", true)]
#[case::flag("ctx.monitor.enabled", true)]
#[case::literal("true", true)]
#[case::nothing_returned("if (ctx.results[0].hits.total.value > 100) { return true }", false)]
#[case::variable(
    "def n = ctx.results[0].hits.total.value; return n > 10 && n < 20",
    true
)]
#[case::variable_with_a_path(
    "def r = ctx.results[0]; int n = r.hits.total.value; return n / 5 == 2",
    true
)]
#[case::variable_with_an_index("def a = ctx.results; a[0].hits.total.value > 20", false)]
#[case::variable_in_a_block(
    "if (ctx.error == null) { def n = 3; return n == 3 } return false",
    true
)]
#[case::a_name_with_digits("ctx.results[0].aggregations.p95.value == null", true)]
#[case::over_lines("ctx.results[0]\n  .hits.total.value\n > 10", true)]
fn a_condition_holds_or_not(#[case] source: &str, #[case] expected: bool) {
    let condition = Condition::parse(source).expect("a condition");
    assert_eq!(condition.holds(&ctx()), Ok(expected));
}

#[rstest]
#[case::nothing_there("ctx.results[0].aggregations.other.value > 1", Failure::Null)]
#[case::past_the_end("ctx.results[1].hits.total.value > 1", Failure::Null)]
#[case::a_number("ctx.results[0].hits.total.value", Failure::Type)]
#[case::a_text("ctx.monitor.name > 1", Failure::Type)]
#[case::an_object("ctx.results[0]", Failure::Type)]
fn a_condition_that_cannot_be_decided_is_an_error(#[case] source: &str, #[case] why: Failure) {
    let condition = Condition::parse(source).expect("a condition");
    assert_eq!(condition.holds(&ctx()), Err(why));
}

#[rstest]
#[case::nothing_of_ctx("ctx.foo > 1")]
#[case::ctx_itself("ctx != null")]
#[case::a_counted_loop("for (int i = 0; i < 3; i++) { return true }")]
#[case::a_class("Instant.now() == null")]
#[case::an_unknown_method("ctx.results.stream() == null")]
#[case::an_unknown_variable("n > 1")]
#[case::an_assignment("def n = 1; n = 2; return true")]
#[case::a_type_as_a_name("def int = 1; return true")]
#[case::a_path_of_a_number("def n = 1; return n.size() == 1")]
#[case::open_brackets("ctx.results[0.hits.total.value > 1")]
#[case::no_index("ctx.results[] == null")]
#[case::two_dots("ctx.results..hits == null")]
#[case::a_dot_at_the_end("ctx.results[0]. == null")]
#[case::an_open_text("ctx.monitor.name == 'x")]
#[case::empty_names("ctx..results == null")]
fn what_edgewit_does_not_run_is_refused(#[case] source: &str) {
    assert_eq!(Condition::parse(source), None);
}

/// Each variable names the one before twice, which would double the work every time.
#[test]
fn variables_do_not_make_a_script_larger_than_allowed() {
    let more = ('b'..='z').zip('a'..);
    let more: Vec<String> = more
        .map(|(name, before)| format!("def {name} = {before} + {before};"))
        .collect();
    let source = format!("def a = 1;{}return z > 1", more.concat());
    assert_eq!(Condition::parse(&source), None);
}

/// Reading a variable counts as much as what it stands for, not as all that came before it.
#[test]
fn many_variables_fit_when_each_is_small() {
    let names = 'a'..='t';
    let made: Vec<String> = names
        .clone()
        .map(|name| format!("def {name} = 1 + 1;"))
        .collect();
    let read: Vec<String> = names.map(|name| name.to_string()).collect();
    let source = format!("{}return {} == 40", made.concat(), read.join(" + "));
    let condition = Condition::parse(&source).expect("a condition");
    assert_eq!(condition.holds(&ctx()), Ok(true));
}
