//! Monitors of teams (ADR 0451): the backend roles that OpenSearch 3.10.1 lets see and change a monitor, and its texts.

use axum::http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    as_user,
    fixture::{Fixture, file, fixture_with},
};

mod data_sources;
mod ppl;

const USERS: &str = "
admin: {hash: HASH, backend_roles: [admin]}
ann: {hash: HASH, backend_roles: [a]}
abe: {hash: HASH, backend_roles: [a, b]}
bob: {hash: HASH, backend_roles: [b]}
zoe: {hash: HASH}
";
const ROLES: &str = "
worker:
  cluster_permissions: ['*']
  index_permissions: [{index_patterns: ['logs', 'sums'], allowed_actions: ['*']}]
";
const MAPPING: &str = "
all_access: {backend_roles: [admin]}
worker: {users: [ann, abe, bob, zoe]}
";

const FILTER: &str = "plugins.alerting.filter_by_backend_roles";
const STRATEGY: &str = "plugins.alerting.filter_by_backend_roles_access_strategy";
const MONITORS: &str = "/_plugins/_alerting/monitors";
const WORKFLOWS: &str = "/_plugins/_alerting/workflows";
const COMMENTS: &str = "/_plugins/_alerting/comments";
const NO_ROLES: &str = "User doesn't have backend roles configured. Contact administrator";

pub(super) struct Teams(Fixture);

impl Teams {
    /// A node with an index and monitors, where the settings say nothing yet.
    pub(super) async fn start() -> Self {
        Self::start_with(Vec::new()).await
    }

    /// [`Teams::start`] with more files of the security configuration.
    pub(super) async fn start_with(mut extra: Vec<(&str, String)>) -> Self {
        extra.extend([
            ("internal_users.yml", file("internalusers", USERS)),
            ("roles.yml", file("roles", ROLES)),
            ("roles_mapping.yml", file("rolesmapping", MAPPING)),
        ]);
        let teams = Self(fixture_with(&extra, |_| None).with_monitors());
        let document = Some(json!({"level": "error"}));
        teams
            .ok("admin", "PUT /logs/_doc/1?refresh=true", document)
            .await;
        teams
    }

    pub(super) async fn call(
        &self,
        user: &str,
        request: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        let (name, value) = as_user(user);
        let mut request = self.0.server.method(method, path).add_header(name, value);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let answer = request.await;
        (answer.status_code(), answer.json())
    }

    pub(super) async fn ok(&self, user: &str, request: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.call(user, request, body).await;
        assert!(status.is_success(), "{user} {request}: {status} {answer}");
        answer
    }

    /// Why `user` gets a 403.
    async fn refused(&self, user: &str, request: &str, body: Option<Value>) -> String {
        let (status, answer) = self.call(user, request, body).await;
        assert_eq!(status, 403, "{user} {request}: {answer}");
        assert_eq!(answer["error"]["type"], "alerting_exception");
        text(&answer["error"]["reason"])
    }

    /// The id of a new monitor of `user`.
    async fn monitor(&self, user: &str) -> String {
        let make = format!("POST {MONITORS}");
        let stored = self.ok(user, &make, Some(monitor(user))).await;
        text(&stored["_id"])
    }

    pub(super) async fn set(&self, settings: Value) {
        let body = Some(json!({"persistent": settings}));
        self.ok("admin", "PUT /_cluster/settings", body).await;
    }

    /// The names of the monitors and workflows that `user` finds.
    async fn seen(&self, user: &str) -> Vec<String> {
        let all = Some(json!({"query": {"match_all": {}}, "size": 100}));
        let find = format!("POST {MONITORS}/_search");
        let found = self.ok(user, &find, all).await;
        let hits = found["hits"]["hits"].as_array().into_iter().flatten();
        let mut names: Vec<String> = hits.map(|hit| text(&hit["_source"]["name"])).collect();
        names.sort_unstable();
        names
    }

    /// Runs what `path` names, and keeps its alerts.
    async fn run(&self, user: &str, path: &str) {
        self.ok(user, &format!("POST {path}/_execute?dryrun=false"), None)
            .await;
    }

    /// The names of the monitors with an alert that `user` sees.
    async fn alerts(&self, user: &str) -> Vec<Value> {
        let answer = self.ok(user, &format!("GET {MONITORS}/alerts"), None).await;
        answer["alerts"].as_array().cloned().unwrap_or_default()
    }
}

pub(super) fn text(value: &Value) -> String {
    value.as_str().expect("a text").to_owned()
}

fn monitor(name: &str) -> Value {
    json!({
        "type": "monitor", "name": name, "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": ["logs"], "query": {"size": 0}}}],
        "triggers": [{"name": "always", "severity": "1", "actions": [],
            "condition": {"script": {"source": "return true", "lang": "painless"}}}],
    })
}

fn workflow(name: &str, monitors: &[&str]) -> Value {
    let delegates = monitors
        .iter()
        .zip(1..)
        .map(|(id, order)| json!({"order": order, "monitor_id": id}));
    let delegates: Vec<Value> = delegates.collect();
    json!({
        "type": "workflow", "workflow_type": "composite", "name": name, "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"composite_input": {"sequence": {"delegates": delegates}}}],
        "triggers": [],
    })
}

fn shared(mut with: Value, roles: &[&str]) -> Value {
    with["rbac_roles"] = json!(roles);
    with
}

fn no_monitor(id: &str) -> String {
    format!("Do not have permissions to resource, monitor, with id, {id}")
}

#[rstest]
#[case::one_in_common("intersect", ["ann abe", "ann abe bob", "abe bob"])]
#[case::all_of_the_monitor("all", ["ann", "ann abe bob", "bob"])]
#[case::the_same("exact", ["ann", "abe", "bob"])]
#[tokio::test]
async fn a_monitor_opens_for_the_backend_roles_that_the_setting_says(
    #[case] strategy: &str,
    #[case] opens: [&str; 3],
) {
    let teams = Teams::start().await;
    let users = ["ann", "abe", "bob"];
    let mut stored = Vec::new();
    for user in users {
        stored.push(teams.monitor(user).await);
    }
    let nobodys = teams.monitor("zoe").await;
    teams.set(json!({FILTER: true, STRATEGY: strategy})).await;

    for (user, opens) in users.iter().zip(opens) {
        for (owner, id) in users.iter().zip(&stored) {
            let get = format!("GET {MONITORS}/{id}");
            if opens.split(' ').any(|name| name == *owner) {
                teams.ok(user, &get, None).await;
            } else {
                assert_eq!(teams.refused(user, &get, None).await, no_monitor(id));
            }
        }
    }
    let (status, _) = teams
        .call("ann", &format!("GET {MONITORS}/{nobodys}"), None)
        .await;
    assert_eq!(status == 200, strategy == "all");
    // A list shows what one backend role is shared with, whatever the setting says.
    assert_eq!(teams.seen("ann").await, ["abe", "ann"]);
    assert_eq!(teams.seen("bob").await, ["abe", "bob"]);
    assert_eq!(teams.seen("zoe").await, [""; 0]);
    assert_eq!(teams.seen("admin").await, ["abe", "ann", "bob", "zoe"]);
}

#[tokio::test]
async fn another_team_can_do_nothing_with_a_monitor() {
    let teams = Teams::start().await;
    let id = teams.monitor("ann").await;
    let at = format!("{MONITORS}/{id}");
    let named = Some(json!({"alerts": ["x"]}));
    teams.ok("bob", &format!("GET {at}"), None).await;
    teams.set(json!({FILTER: true})).await;

    for (request, body) in [
        (format!("GET {at}"), None),
        (format!("PUT {at}"), Some(monitor("bob"))),
        (format!("DELETE {at}"), None),
        (format!("POST {at}/_execute"), None),
    ] {
        let reason = teams.refused("bob", &request, body.clone()).await;
        assert_eq!(reason, no_monitor(&id), "{request}");
        if !request.ends_with("_execute") {
            assert_eq!(teams.refused("zoe", &request, body).await, NO_ROLES);
        }
    }
    let acknowledge = format!("POST {at}/_acknowledge/alerts");
    assert_eq!(
        teams.refused("bob", &acknowledge, named.clone()).await,
        "Not allowed to acknowledge alerts for this monitor"
    );
    teams.ok("abe", &acknowledge, named).await;
    let make = format!("POST {MONITORS}");
    let reason = teams.refused("zoe", &make, Some(monitor("zoe"))).await;
    assert_eq!(reason, NO_ROLES);

    for user in ["abe", "admin"] {
        teams
            .ok(user, &format!("PUT {at}"), Some(monitor(user)))
            .await;
        // It stays the team's, whoever writes it.
        teams.ok("ann", &format!("GET {at}"), None).await;
        assert_eq!(
            teams.refused("bob", &format!("GET {at}"), None).await,
            no_monitor(&id)
        );
    }
    teams.ok("ann", &format!("DELETE {at}"), None).await;
}

#[tokio::test]
async fn a_request_can_say_which_backend_roles_share_a_monitor() {
    let teams = Teams::start().await;
    let make = format!("POST {MONITORS}");
    let foreign =
        "User specified backend roles that they don't have access to. Contact administrator";
    let nobody = "Non-admin user are not allowed to specify an empty set of backend roles.";
    for (user, roles, reason) in [("ann", &["b"][..], foreign), ("ann", &[], nobody)] {
        let body = Some(shared(monitor("x"), roles));
        assert_eq!(teams.refused(user, &make, body).await, reason);
    }
    let mut unreadable = monitor("x");
    unreadable["rbac_roles"] = json!("a");
    let (status, _) = teams.call("ann", &make, Some(unreadable)).await;
    assert_eq!(status, 400);
    teams.set(json!({FILTER: true})).await;

    let stored = teams
        .ok("abe", &make, Some(shared(monitor("x"), &["a"])))
        .await;
    let id = text(&stored["_id"]);
    assert_eq!(stored["monitor"].get("rbac_roles"), None);
    let (get, put) = (
        format!("GET {MONITORS}/{id}"),
        format!("PUT {MONITORS}/{id}"),
    );
    assert_eq!(teams.refused("bob", &get, None).await, no_monitor(&id));
    teams
        .ok("abe", &put, Some(shared(monitor("x"), &["a", "b"])))
        .await;
    teams.ok("bob", &get, None).await;
    // Ann takes away none of the roles that are not hers.
    teams
        .ok("ann", &put, Some(shared(monitor("x"), &["a"])))
        .await;
    teams.ok("bob", &get, None).await;
    teams
        .ok("admin", &put, Some(shared(monitor("x"), &[])))
        .await;
    assert_eq!(teams.refused("abe", &get, None).await, no_monitor(&id));
}

#[tokio::test]
async fn a_team_sees_its_own_alerts_and_the_comments_on_them() {
    let teams = Teams::start().await;
    for user in ["ann", "bob"] {
        let id = teams.monitor(user).await;
        teams.run(user, &format!("{MONITORS}/{id}")).await;
        let mine = teams.alerts(user).await;
        let mine = mine.iter().find(|alert| alert["monitor_name"] == user);
        let alert = text(&mine.expect("an alert")["id"]);
        let comment = Some(json!({"content": format!("by {user}")}));
        teams
            .ok(user, &format!("POST {COMMENTS}/{alert}"), comment)
            .await;
    }
    teams.set(json!({FILTER: true})).await;

    let find = format!("POST {COMMENTS}/_search");
    let all = json!({"query": {"match_all": {}}});
    for (user, theirs) in [
        ("ann", &["ann"][..]),
        ("abe", &["ann", "bob"]),
        ("zoe", &[]),
        ("admin", &["ann", "bob"]),
    ] {
        let alerts = teams.alerts(user).await;
        let mut names: Vec<&Value> = alerts.iter().map(|alert| &alert["monitor_name"]).collect();
        names.sort_by_key(ToString::to_string);
        assert_eq!(names, theirs, "{user}");
        let found = teams.ok(user, &find, Some(all.clone())).await;
        assert_eq!(found["hits"]["total"]["value"], theirs.len(), "{user}");
    }
    let of_bob = teams.alerts("bob").await;
    let alert = text(&of_bob[0]["id"]);
    let comment = Some(json!({"content": "from outside"}));
    let reason = teams
        .refused("ann", &format!("POST {COMMENTS}/{alert}"), comment)
        .await;
    assert_eq!(reason, no_monitor(&text(&of_bob[0]["monitor_id"])));
    // An aggregation can look past the query.
    let around = json!({"size": 0, "aggs": {"all": {"global": {}}}});
    let (status, _) = teams.call("ann", &find, Some(around)).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn a_workflow_is_its_teams_and_runs_only_monitors_that_the_writer_sees() {
    let teams = Teams::start().await;
    let (of_ann, of_bob) = (teams.monitor("ann").await, teams.monitor("bob").await);
    teams.set(json!({FILTER: true})).await;
    let make = format!("POST {WORKFLOWS}");
    let reason = teams.refused("bob", &make, Some(workflow("w", &[&of_ann])));
    assert_eq!(
        reason.await,
        format!("User doesn't have read permissions for one or more configured monitors {of_ann}")
    );

    let both = Some(workflow("w", &[&of_ann, &of_bob]));
    let stored = teams.ok(
        "abe",
        &make,
        Some(shared(workflow("w", &[&of_ann, &of_bob]), &["a"])),
    );
    let id = text(&stored.await["_id"]);
    let at = format!("{WORKFLOWS}/{id}");
    let elsewhere = format!("Do not have permissions to resource, workflow, with id, {id}");
    let named = Some(json!({"alerts": ["x"]}));
    for (request, body) in [
        (format!("GET {at}"), None),
        (format!("POST {at}/_execute"), None),
        (format!("POST {at}/_acknowledge/alerts"), named),
        (format!("PUT {at}"), Some(workflow("w", &[&of_bob]))),
    ] {
        assert_eq!(teams.refused("bob", &request, body).await, elsewhere);
    }
    assert_eq!(teams.seen("ann").await, ["ann", "w"]);
    assert_eq!(teams.seen("bob").await, ["bob"]);
    teams.ok("abe", &format!("PUT {at}"), both).await;
    assert_eq!(
        teams.refused("bob", &format!("DELETE {at}"), None).await,
        "Not allowed to delete this workflow!"
    );
    let with_monitors = format!("DELETE {at}?deleteDelegateMonitors=true");
    assert_eq!(
        teams.refused("ann", &with_monitors, None).await,
        format!("Not allowed to delete {of_bob} monitors")
    );
    teams.ok("abe", &with_monitors, None).await;
    assert_eq!(teams.seen("admin").await, [""; 0]);
}
