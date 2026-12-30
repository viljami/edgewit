//! What a run makes of the rows that it found.

use rstest::rstest;

use super::*;
use crate::{
    alert::{Alert, State},
    run::{Found, Outcome},
};

fn answer(rows: &[(&str, i64)]) -> Value {
    json!({
        "schema": [{"name": "host", "type": "string"}, {"name": "n", "type": "long"}],
        "datarows": rows,
        "total": rows.len(),
        "size": rows.len(),
    })
}

#[test]
fn rows_have_the_names_of_their_columns() {
    let answer = answer(&[("a", 1), ("b", 2)]);
    let longest = answer.to_string().len();
    let rows = Rows::read(&answer, longest);
    assert_eq!(rows.count, 2);
    assert_eq!(
        rows.rows,
        [json!({"host": "a", "n": 1}), json!({"host": "b", "n": 2})]
    );
    let rows = Rows::read(&answer, longest - 1);
    assert_eq!(rows.count, 2);
    assert_eq!(
        rows.rows,
        [json!({"message": "The PPL Query results were too large and thus excluded."})]
    );
}

#[test]
fn rows_are_counted_when_the_answer_does_not_say_how_many() {
    let rows = Rows::read(
        &json!({"schema": [{"name": "n"}], "datarows": [[1], [2]]}),
        100,
    );
    assert_eq!(rows.count, 2);
}

fn judge(monitor: &Monitor, result: Result<Value, String>, ppl: Answers) -> (Vec<Outcome>, Value) {
    judge_after(monitor, result, ppl, &[])
}

fn judge_after(
    monitor: &Monitor,
    result: Result<Value, String>,
    ppl: Answers,
    open: &[Alert],
) -> (Vec<Outcome>, Value) {
    let found = Found {
        scripts: crate::run::Scripts::default(),
        cluster: None,
        monitor,
        id: "m1",
        version: 1,
        execution: "m1_x",
        start: NOW - 60_000,
        end: NOW,
        result,
        ppl,
        now: NOW,
    };
    let outcomes = found.judge(open, &mut || "new".to_owned());
    let answer = found.answer(&outcomes);
    (outcomes, answer)
}

fn found(rows: &[(&str, i64)]) -> Rows {
    Rows::read(&answer(rows), 1000)
}

#[rstest]
#[case::greater(">", [false, false, true])]
#[case::greater_or_equal(">=", [false, true, true])]
#[case::less("<", [true, false, false])]
#[case::less_or_equal("<=", [true, true, false])]
#[case::equal("==", [false, true, false])]
#[case::not_equal("!=", [true, false, true])]
fn a_trigger_compares_the_number_of_rows(#[case] sign: &str, #[case] expected: [bool; 3]) {
    let monitor = with(&[count(sign, 1)]);
    let all = [("a", 1), ("b", 2)];
    let fired = [0, 1, 2].map(|rows| {
        let answers = Answers {
            all: Some(found(&all[..rows])),
            narrowed: BTreeMap::new(),
        };
        judge(&monitor, Ok(Value::Null), answers).1["trigger_results"]["t1"]["triggered"] == true
    });
    assert_eq!(fired, expected);
}

const SAYS: &str = "{{ctx.trigger.type}} {{ctx.monitor.inputs.0.ppl_input.query}}\
                    {{#ctx.ppl_query_results}} {{host}}={{n}}{{/ctx.ppl_query_results}} {{ctx.error}}";

fn telling(id: &str, more: &Value) -> Value {
    let action = json!({
        "id": "a1", "name": "tell", "destination_id": "c1", "message_template": {"source": SAYS},
    });
    let mut fields = json!({"id": id, "actions": [action]});
    change(&mut fields, more);
    trigger(&fields)
}

fn both() -> Monitor {
    with(&[
        telling(
            "all",
            &json!({"type": "number_of_results", "num_results_condition": ">", "num_results_value": 1}),
        ),
        telling(
            "b",
            &json!({"type": "custom", "custom_condition": "where n > 1"}),
        ),
    ])
}

#[test]
fn each_trigger_is_about_the_rows_that_it_asked_for() {
    let answers = Answers {
        all: Some(found(&[("a", 1), ("b", 2)])),
        narrowed: BTreeMap::from([("b".to_owned(), Ok(found(&[("b", 2)])))]),
    };
    let (outcomes, answer) = judge(&both(), Ok(Value::Null), answers);
    let (a, b) = (json!({"host": "a", "n": 1}), json!({"host": "b", "n": 2}));
    assert_eq!(
        answer["input_results"],
        json!({"results": [], "ppl_num_results": 2, "ppl_query_results": [a, b], "error": null})
    );
    assert_eq!(
        answer["trigger_results"]["all"]["ppl_query_results"],
        json!([])
    );
    assert_eq!(
        answer["trigger_results"]["b"]["ppl_query_results"],
        json!([b])
    );
    let said = outcomes
        .iter()
        .map(|outcome| outcome.messages[0].text.as_str());
    assert_eq!(
        said.collect::<Vec<_>>(),
        [
            "number_of_results source=logs a=1 b=2 ",
            "custom source=logs b=2 "
        ]
    );
    let kept = outcomes.iter().map(|outcome| &outcome.alerts[0]);
    let kept: Vec<_> = kept
        .map(|alert| (alert.query.as_deref(), alert.query_results.as_slice()))
        .collect();
    let query = Some("source=logs");
    assert_eq!(kept, [(query, &[a, b.clone()][..]), (query, &[b][..])]);
}

#[test]
fn a_custom_trigger_without_rows_does_not_fire() {
    let answers = Answers {
        all: Some(Rows::default()),
        narrowed: BTreeMap::from([("b".to_owned(), Ok(found(&[])))]),
    };
    let (_, answer) = judge(&both(), Ok(Value::Null), answers);
    let triggers = &answer["trigger_results"];
    assert_eq!(triggers["all"]["triggered"], false);
    assert_eq!(triggers["b"]["triggered"], false);
}

#[test]
fn a_query_that_fails_makes_an_alert_that_says_why() {
    let (outcomes, answer) = judge(
        &both(),
        Err("no such index [logs]".to_owned()),
        Answers::default(),
    );
    assert_eq!(
        answer["input_results"],
        json!({
            "results": [], "ppl_num_results": null, "ppl_query_results": [], "error": "no such index [logs]",
        })
    );
    let alert = &outcomes[0].alerts[0];
    assert_eq!(alert.state, State::Error);
    assert!(alert.query_results.is_empty());
    let why = "Did not receive a number of results from PPL query execution: all";
    assert_eq!(answer["trigger_results"]["all"]["error"], why);
    assert_eq!(
        outcomes[0].messages[0].text,
        format!("number_of_results source=logs {why}")
    );
}

#[test]
fn a_condition_that_fails_is_the_error_of_its_trigger() {
    let answers = Answers {
        all: Some(found(&[("a", 1)])),
        narrowed: BTreeMap::from([("b".to_owned(), Err("no such field".to_owned()))]),
    };
    let (outcomes, answer) = judge(&both(), Ok(Value::Null), answers);
    let triggers = &answer["trigger_results"];
    assert_eq!(triggers["all"]["triggered"], false);
    assert_eq!(triggers["b"]["triggered"], true);
    assert_eq!(triggers["b"]["error"], "no such field");
    assert_eq!(outcomes[1].alerts[0].state, State::Error);
}

#[rstest]
#[case::open(State::Active, 1)]
#[case::taken_care_of(State::Acknowledged, 0)]
fn an_alert_has_the_newest_rows_until_somebody_takes_care_of_it(
    #[case] state: State,
    #[case] rows: usize,
) {
    let monitor = with(&[count(">", 0)]);
    let answers = || Answers {
        all: Some(found(&[("a", 1)])),
        narrowed: BTreeMap::new(),
    };
    let mut open = judge(&monitor, Ok(Value::Null), answers())
        .0
        .remove(0)
        .alerts;
    open[0].state = state;
    open[0].query_results = Vec::new();
    let (outcomes, _) = judge_after(&monitor, Ok(Value::Null), answers(), &open);
    assert_eq!(outcomes[0].alerts[0].query_results.len(), rows);
}
