use edgewit_security::teams::{Member, Sharing};
use serde_json::json;

use super::*;

/// What is shared with the backend roles `owners`.
fn shared(owners: Option<&[&str]>) -> Stored {
    Stored {
        version: 1,
        seq_no: 0,
        monitor: Value::Null,
        user: None,
        owners: owners.map(|roles| roles.iter().map(|role| (*role).to_owned()).collect()),
    }
}

fn team(roles: &[&str]) -> Team {
    Team(teams::Team {
        is_apart: true,
        sharing: Sharing::Exact,
        member: Some(Member {
            backend_roles: roles.iter().map(|role| (*role).to_owned()).collect(),
            is_admin: false,
        }),
    })
}

#[test]
fn alerts_are_found_by_the_monitors_and_workflows_that_the_user_sees() {
    let mut stored = Monitors::default();
    for (id, owners) in [
        ("ours", Some(&["a", "b"][..])),
        ("theirs", Some(&["b"][..])),
        ("nobodys", None),
    ] {
        stored.monitors.insert(id.to_owned(), shared(owners));
        stored
            .workflows
            .insert(format!("{id}-in-order"), shared(owners));
    }
    let mut body = json!({"query": {"bool": {"filter": [{"term": {"state": "ACTIVE"}}]}}});

    team(&["a"]).narrow(&stored, &mut body);

    let seen = json!({"bool": {"should": [
        {"terms": {"monitor_id": ["ours"]}},
        {"bool": {"filter": [
            {"term": {"monitor_id": ""}},
            {"terms": {"workflow_id": ["ours-in-order"]}},
        ]}},
    ]}});
    let expected = json!([{"term": {"state": "ACTIVE"}}, seen]);
    assert_eq!(body["query"]["bool"]["filter"], expected);
}

#[test]
fn nothing_is_left_out_while_teams_are_not_apart_or_nobody_signs_in() {
    let stored = Monitors::default();
    let mut together = team(&["a"]);
    together.0.is_apart = false;
    let mut unknown = team(&[]);
    unknown.0.member = None;
    assert_eq!(together.filter(&stored), None);
    assert_eq!(unknown.filter(&stored), None);
}

#[test]
fn roles_that_are_the_writers_own_are_not_kept_apart_from_them() {
    let roles = |names: &[&str]| -> Vec<String> { names.iter().map(|&n| n.to_owned()).collect() };
    let team = team(&["a", "b"]);
    assert_eq!(team.owners(None, None).ok(), Some(None));
    assert_eq!(team.owners(Some(roles(&["a", "b"])), None).ok(), Some(None));
    let one = roles(&["a"]);
    assert_eq!(team.owners(Some(one.clone()), None).ok(), Some(Some(one)));
}
