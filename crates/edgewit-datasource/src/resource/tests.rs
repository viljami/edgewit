use rstest::rstest;
use serde_json::{Value, json};

use super::Asked;
use crate::{Fault, source::Part};

fn split(path: &str) -> Vec<&str> {
    path.split('/').collect()
}

fn read(path: &str) -> Asked {
    Asked::read(&split(path)).expect("a resource")
}

#[rstest]
#[case::labels("api/v1/labels", Part::Queries, "/api/v1/labels")]
#[case::metadata("api/v1/METADATA", Part::Queries, "/api/v1/metadata")]
#[case::series("api/v1/series", Part::Queries, "/api/v1/series")]
#[case::alerts("api/v1/alerts", Part::Queries, "/api/v1/alerts")]
#[case::label("api/v1/label/a b/values", Part::Queries, "/api/v1/label/a%20b/values")]
#[case::rules("api/v1/rules", Part::Ruler, "/api/v1/rules")]
#[case::namespace("api/v1/rules/ n/s ", Part::Ruler, "")]
#[case::of_one("api/v1/rules/n s", Part::Ruler, "/api/v1/rules/n%20s")]
#[case::firing("alertmanager/api/v2/alerts", Part::Alertmanager, "/api/v2/alerts")]
#[case::groups(
    "alertmanager/api/v2/alerts/groups",
    Part::Alertmanager,
    "/api/v2/alerts/groups"
)]
#[case::receivers(
    "alertmanager/api/v2/receivers",
    Part::Alertmanager,
    "/api/v2/receivers"
)]
#[case::silences("alertmanager/api/v2/silences", Part::Alertmanager, "/api/v2/silences")]
#[case::status("alertmanager/api/v2/status", Part::Alertmanager, "/api/v2/status")]
fn what_a_server_knows_is_asked_where_it_is(
    #[case] path: &str,
    #[case] part: Part,
    #[case] asked: &str,
) {
    match Asked::read(&split(path)) {
        Ok(read) => assert_eq!((read.part, read.path.as_str()), (part, asked)),
        Err(fault) => assert!(asked.is_empty() && fault.is_of_body),
    }
}

#[rstest]
#[case::server("api/v1/nope", "Invalid resource type: nope")]
#[case::alerts("alertmanager/api/v2/nope", "Invalid resource type: alertmanager_nope")]
#[case::path("nope", "Invalid resource type: nope")]
#[case::namespace("api/v1/rules/ ", "Namespace cannot be empty")]
fn what_no_server_knows_is_refused(#[case] path: &str, #[case] why: &str) {
    assert_eq!(Asked::read(&split(path)), Err(Fault::of_body(why)));
}

#[test]
fn silences_and_rules_are_made_and_removed() {
    let of = |asked: Result<Asked, Fault>| asked.map(|asked| (asked.part, asked.path));
    let create = |path: &str| of(Asked::create(&split(path)));
    let delete = |path: &str| of(Asked::delete(&split(path)));
    let at = |part, path: &str| Ok((part, path.to_owned()));
    assert_eq!(
        create("alertmanager/api/v2/silences"),
        at(Part::Alertmanager, "/api/v2/silences")
    );
    assert_eq!(
        create("api/v1/rules/ns"),
        at(Part::Ruler, "/api/v1/rules/ns")
    );
    assert_eq!(
        create("alertmanager/api/v2/alerts"),
        Err(Fault::bad(
            "Invalid prometheus resource type: ALERTMANAGER_ALERTS"
        ))
    );
    assert_eq!(
        create("alertmanager/api/v2/nope"),
        Err(Fault::of_body("Invalid resource type: alertmanager_nope"))
    );
    assert_eq!(
        create("api/v1/labels"),
        Err(Fault::of_body("Invalid resource type: api/v1/labels"))
    );
    assert_eq!(
        delete("alertmanager/api/v2/silence/s/1"),
        Err(Fault::of_body(
            "Invalid resource type: alertmanager/api/v2/silence/s/1"
        ))
    );
    assert_eq!(
        delete("alertmanager/api/v2/silence/s 1"),
        at(Part::Alertmanager, "/api/v2/silence/s%201")
    );
    assert_eq!(
        delete("api/v1/rules/ns"),
        at(Part::Ruler, "/api/v1/rules/ns")
    );
    assert_eq!(
        delete("api/v1/rules/ns/g g"),
        at(Part::Ruler, "/api/v1/rules/ns/g%20g")
    );
    assert_eq!(
        delete("api/v1/rules/ns/ "),
        Err(Fault::of_body("Group name cannot be empty"))
    );
}

fn answered(asked: &Asked, body: &str) -> Value {
    asked.answer(200, body.as_bytes()).expect("an answer")["data"].take()
}

#[test]
fn answers_are_given_on() {
    let data = r#"{"status": "success", "data": ["__name__", "job"]}"#;
    assert_eq!(answered(&read("api/v1/labels"), data), json!(["job"]));
    assert_eq!(
        answered(&read("api/v1/series"), data),
        json!(["__name__", "job"])
    );
    assert_eq!(
        answered(&read("alertmanager/api/v2/status"), r#"{"uptime": "1"}"#),
        json!({"uptime": "1"})
    );
    let silence = Asked::create(&split("alertmanager/api/v2/silences")).expect("a silence");
    assert_eq!(
        answered(&silence, r#"{"silenceID": "1"}"#),
        json!([r#"{"silenceID": "1"}"#])
    );
    let gone = Asked::delete(&split("alertmanager/api/v2/silence/1")).expect("a silence");
    assert_eq!(
        answered(&gone, "whatever"),
        json!([r#"{"status":"success"}"#])
    );
    let rules = Asked::delete(&split("api/v1/rules/ns")).expect("rules");
    assert_eq!(answered(&rules, ""), json!([r#"{"status":"success"}"#]));
    assert_eq!(answered(&rules, "gone"), json!(["gone"]));
}

#[rstest]
#[case::server(
    "api/v1/labels",
    404,
    "Request to Prometheus is Unsuccessful with code: 404. Error details: no"
)]
#[case::ruler(
    "api/v1/rules",
    404,
    "Ruler request failed with code: 404. Error details: no"
)]
#[case::alerts(
    "alertmanager/api/v2/alerts",
    503,
    "Alertmanager request failed with code: 503. Error details: no"
)]
#[case::page(
    "alertmanager/api/v2/alerts",
    200,
    "Alertmanager returned unexpected body"
)]
fn what_a_server_refuses_is_told(#[case] path: &str, #[case] status: u16, #[case] why: &str) {
    let fault = Fault {
        status: 400,
        ..Fault::of_server(why)
    };
    assert_eq!(read(path).answer(status, b"no"), Err(fault));
}

#[rstest]
#[case::prometheus("api/v1/rules", r#"{"status": "success", "data": {"groups": [1]}}"#, json!({"groups": [1]}))]
#[case::groups("api/v1/rules", r#"{"groups": [2]}"#, json!({"groups": [2]}))]
#[case::without_data("api/v1/rules", r#"{"status": "success", "groups": [3]}"#, json!({"status": "success", "groups": [3]}))]
#[case::spaces("api/v1/rules", "north:\n- name: g\n  rules: []\nsouth:\n- name: h\nodd: 1\n",
    json!({"groups": [{"name": "g", "rules": [], "file": "north"}, {"name": "h", "file": "south"}]}))]
#[case::list("api/v1/rules/ns", "- name: g\n", json!({"groups": [{"name": "g", "file": "ns"}]}))]
#[case::nameless("api/v1/rules", "- name: g\n", json!({"groups": [{"name": "g"}]}))]
#[case::nothing("api/v1/rules", "", json!({"groups": []}))]
#[case::text("api/v1/rules", "nothing", json!({"groups": []}))]
fn rules_are_read_from_every_ruler(#[case] path: &str, #[case] body: &str, #[case] groups: Value) {
    assert_eq!(answered(&read(path), body), groups);
}
