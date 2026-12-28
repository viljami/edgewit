//! Index policies, rollups, transforms, snapshot policies and notification channels of teams (ADR 0452), with the texts
//! of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::teams::{Teams, text};

const INDICES: &str = "plugins.index_management.filter_by_backend_roles";
const SNAPSHOTS: &str = "plugins.snapshot_management.filter_by_backend_roles";
const CHANNELS: &str = "opensearch.notifications.general.filter_by_backend_roles";
const STRATEGY: &str = "opensearch.notifications.general.filter_by_backend_roles_access_strategy";
const CONFIGS: &str = "/_plugins/_notifications/configs";
const NO_ROLES: &str = "User doesn't have backend roles configured. Contact administrator";

/// One kind of what index management keeps.
#[derive(Clone, Copy)]
struct Kind {
    filter: &'static str,
    /// Where they are.
    path: &'static str,
    /// How a refusal names one.
    what: &'static str,
    /// The method that makes one.
    make: &'static str,
    /// The body that makes one.
    body: fn() -> Value,
    /// The key of a list.
    list: &'static str,
    /// Where one's id is in a list.
    id: &'static str,
    /// Whether it can be turned on and off.
    is_job: bool,
}

const POLICIES: Kind = Kind {
    filter: INDICES,
    path: "/_plugins/_ism/policies",
    what: "policy",
    make: "PUT",
    body: || {
        json!({"policy": {"description": "d", "default_state": "s",
            "states": [{"name": "s", "actions": [], "transitions": []}]}})
    },
    list: "policies",
    id: "/_id",
    is_job: false,
};
const ROLLUPS: Kind = Kind {
    path: "/_plugins/_rollup/jobs",
    what: "rollup",
    body: || {
        json!({"rollup": {
            "enabled": false, "description": "d", "source_index": "logs", "target_index": "sums", "page_size": 10,
            "schedule": {"interval": {"period": 1, "unit": "Days", "start_time": 1}}, "continuous": false,
            "dimensions": [{"date_histogram": {"source_field": "at", "fixed_interval": "1h"}}], "metrics": [],
        }})
    },
    list: "rollups",
    is_job: true,
    ..POLICIES
};
const TRANSFORMS: Kind = Kind {
    path: "/_plugins/_transform",
    what: "transform",
    body: || {
        json!({"transform": {
            "enabled": false, "description": "d", "source_index": "logs", "target_index": "sums", "page_size": 10,
            "schedule": {"interval": {"period": 1, "unit": "Days", "start_time": 1}},
            "data_selection_query": {"match_all": {}},
            "groups": [{"terms": {"source_field": "level.keyword", "target_field": "level"}}], "aggregations": {},
        }})
    },
    list: "transforms",
    ..ROLLUPS
};
const SNAPSHOT_POLICIES: Kind = Kind {
    filter: SNAPSHOTS,
    path: "/_plugins/_sm/policies",
    what: "snapshot management policy",
    make: "POST",
    body: || {
        json!({"creation": {"schedule": {"cron": {"expression": "0 8 * * *", "timezone": "UTC"}}},
            "snapshot_config": {"repository": "r"}, "enabled": false})
    },
    list: "policies",
    id: "/sm_policy/name",
    is_job: true,
};

/// The type and reason of the 403 that `user` gets.
async fn refused(
    teams: &Teams,
    user: &str,
    request: &str,
    body: Option<Value>,
) -> (String, String) {
    let (status, answer) = teams.call(user, request, body).await;
    assert_eq!(status, 403, "{user} {request}: {answer}");
    let error = &answer["error"];
    (text(&error["type"]), text(&error["reason"]))
}

impl Kind {
    fn at(self, id: &str) -> String {
        format!("{}/{id}", self.path)
    }

    async fn make(self, teams: &Teams, user: &str, id: &str) {
        let request = format!("{} {}", self.make, self.at(id));
        teams.ok(user, &request, Some((self.body)())).await;
    }

    /// The request that replaces `id` by itself.
    async fn replace(self, teams: &Teams, id: &str) -> String {
        let stored = teams
            .ok("admin", &format!("GET {}", self.at(id)), None)
            .await;
        let (seq_no, term) = (&stored["_seq_no"], &stored["_primary_term"]);
        format!(
            "PUT {}?if_seq_no={seq_no}&if_primary_term={term}",
            self.at(id)
        )
    }

    async fn listed(self, teams: &Teams, user: &str) -> Vec<String> {
        let answer = teams.ok(user, &format!("GET {}", self.path), None).await;
        let all = answer[self.list].as_array().into_iter().flatten();
        let ids: Vec<String> = all
            .map(|one| text(one.pointer(self.id).expect("an id")))
            .collect();
        assert_eq!(answer[format!("total_{}", self.list)], ids.len());
        ids
    }
}

#[rstest]
#[case::index_policies(POLICIES)]
#[case::rollups(ROLLUPS)]
#[case::transforms(TRANSFORMS)]
#[case::snapshot_policies(SNAPSHOT_POLICIES)]
#[tokio::test]
async fn another_team_can_do_nothing(#[case] kind: Kind) {
    let teams = Teams::start().await;
    let day = Some(json!({"level": "error", "at": "2026-01-01T00:00:00Z"}));
    teams.ok("admin", "PUT /logs/_doc/2", day).await;
    for (user, id) in [("ann", "ours"), ("bob", "theirs"), ("zoe", "nobodys")] {
        kind.make(&teams, user, id).await;
    }
    let at = kind.at("ours");
    teams.ok("bob", &format!("GET {at}"), None).await;
    teams.set(json!({kind.filter: true})).await;

    let foreign = (
        "index_management_exception".to_owned(),
        format!("Do not have permission for {} [ours]", kind.what),
    );
    let replace = kind.replace(&teams, "ours").await;
    let body = Some((kind.body)());
    let mut requests = vec![(format!("GET {at}"), None), (replace, body.clone())];
    if kind.is_job {
        requests.push((format!("POST {at}/_start"), None));
        requests.push((format!("POST {at}/_stop"), None));
    }
    for (request, body) in requests {
        let found = refused(&teams, "bob", &request, body).await;
        assert_eq!(found, foreign, "{request}");
    }
    let found = refused(&teams, "bob", &format!("DELETE {at}"), None).await;
    if kind.what == "transform" {
        let reason = "Don't have permission to delete some/all transforms in [[ours]]";
        assert_eq!(found, ("status_exception".to_owned(), reason.to_owned()));
    } else {
        assert_eq!(found, foreign);
    }

    assert_eq!(kind.listed(&teams, "ann").await, ["ours"]);
    assert_eq!(kind.listed(&teams, "abe").await, ["ours", "theirs"]);
    assert_eq!(kind.listed(&teams, "zoe").await, [""; 0]);
    let all = ["nobodys", "ours", "theirs"];
    assert_eq!(kind.listed(&teams, "admin").await, all);

    let request = format!("{} {}", kind.make, kind.at("new"));
    let (error, reason) = refused(&teams, "zoe", &request, body.clone()).await;
    assert_eq!((error, reason.as_str()), (foreign.0, NO_ROLES));

    // It is of the backend roles of who wrote it last.
    let replace = kind.replace(&teams, "ours").await;
    teams.ok("abe", &replace, body).await;
    teams.ok("bob", &format!("GET {at}"), None).await;
    teams.ok("bob", &format!("DELETE {at}"), None).await;
    let (status, _) = teams.call("bob", &format!("GET {at}"), None).await;
    assert_eq!(status, 404);
}

#[rstest]
#[case::rollups(ROLLUPS, json!({"ours": null, "theirs": {"metadata_id": null, "rollup_metadata": null}}))]
#[case::transforms(TRANSFORMS, json!({"ours": null, "theirs": {"metadata_id": null, "transform_metadata": null}}))]
#[tokio::test]
async fn an_explanation_of_another_teams_job_is_empty(#[case] kind: Kind, #[case] expected: Value) {
    let teams = Teams::start().await;
    kind.make(&teams, "ann", "ours").await;
    kind.make(&teams, "bob", "theirs").await;
    teams.set(json!({INDICES: true})).await;

    let explain = format!("GET {}/_explain", kind.at("ours,theirs"));
    assert_eq!(teams.ok("bob", &explain, None).await, expected);
}

#[tokio::test]
async fn an_explanation_leaves_out_another_teams_snapshot_policy() {
    let teams = Teams::start().await;
    SNAPSHOT_POLICIES.make(&teams, "ann", "ours").await;
    SNAPSHOT_POLICIES.make(&teams, "bob", "theirs").await;
    teams.set(json!({SNAPSHOTS: true})).await;

    let explain = format!("GET {}/_explain", SNAPSHOT_POLICIES.at("*"));
    let found = teams.ok("bob", &explain, None).await;
    let policies = found["policies"].as_array().expect("policies");
    let names: Vec<&Value> = policies.iter().map(|policy| &policy["name"]).collect();
    assert_eq!(names, ["theirs"]);
}

#[tokio::test]
async fn an_index_gets_no_policy_of_another_team() {
    let teams = Teams::start().await;
    POLICIES.make(&teams, "ann", "ours").await;
    POLICIES.make(&teams, "bob", "theirs").await;
    teams.set(json!({INDICES: true})).await;

    let named = |id: &str| Some(json!({"policy_id": id}));
    let foreign = "Do not have permission for policy [ours]";
    let add = "POST /_plugins/_ism/add/logs";
    let change = "POST /_plugins/_ism/change_policy/logs";
    let simulate = "POST /_plugins/_ism/simulate";
    let indices = json!({"policy_id": "ours", "indices": ["logs"]});
    for (request, body) in [
        (add, named("ours")),
        (change, named("ours")),
        (simulate, Some(indices)),
    ] {
        let (_, reason) = refused(&teams, "bob", request, body).await;
        assert_eq!(reason, foreign, "{request}");
    }
    for request in [add, change] {
        let (_, reason) = refused(&teams, "zoe", request, named("theirs")).await;
        assert_eq!(reason, NO_ROLES);
        teams.ok("bob", request, named("theirs")).await;
        let (status, _) = teams.call("bob", request, named("nope")).await;
        assert_eq!(status, 404, "{request}");
    }
}

fn hook(id: &str) -> Value {
    json!({"config_id": id, "config": {"name": id, "config_type": "webhook",
        "webhook": {"url": "http://127.0.0.1:1/x"}}})
}

/// The ids that `user` finds at `path`, below `list`.
async fn channels(teams: &Teams, user: &str, path: &str, list: &str) -> Vec<String> {
    let answer = teams.ok(user, &format!("GET {path}"), None).await;
    let all = answer[list].as_array().into_iter().flatten();
    let mut ids: Vec<String> = all.map(|one| text(&one["config_id"])).collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn another_team_can_do_nothing_with_a_channel() {
    let teams = Teams::start().await;
    let make = format!("POST {CONFIGS}");
    for (user, id) in [("ann", "ours"), ("bob", "theirs"), ("zoe", "nobodys")] {
        teams.ok(user, &make, Some(hook(id))).await;
    }
    teams.set(json!({CHANNELS: true})).await;

    let missing = format!("{NO_ROLES}.");
    for (request, body) in [
        (format!("GET {CONFIGS}/ours"), None),
        (format!("GET {CONFIGS}?config_id_list=theirs,ours"), None),
        (format!("PUT {CONFIGS}/ours"), Some(hook("ours"))),
        (format!("DELETE {CONFIGS}/ours"), None),
        (format!("DELETE {CONFIGS}?config_id_list=theirs,ours"), None),
    ] {
        let (kind, reason) = refused(&teams, "bob", &request, body.clone()).await;
        let expected = "Permission denied for NotificationConfig ours";
        assert_eq!(
            (kind.as_str(), reason.as_str()),
            ("status_exception", expected)
        );
        assert_eq!(refused(&teams, "zoe", &request, body).await.1, missing);
    }
    let test = "/_plugins/_notifications/feature/test/ours";
    let denied = json!({"event_status_list": [{
        "config_id": "ours", "config_type": "none", "config_name": "invalid-access", "email_recipient_status": [],
        "delivery_status": {"status_code": "403", "status_text": "Access denied for channel ours"},
    }]});
    for method in ["GET", "POST"] {
        let request = format!("{method} {test}");
        let (_, reason) = refused(&teams, "bob", &request, None).await;
        let reason: Value = serde_json::from_str(&reason).expect("JSON");
        assert_eq!(reason, denied);
        assert_eq!(refused(&teams, "zoe", &request, None).await.1, missing);
    }
    let list = "/_plugins/_notifications/channels";
    for request in [make, format!("GET {CONFIGS}"), format!("GET {list}")] {
        let body = request.starts_with("POST").then(|| hook("new"));
        assert_eq!(refused(&teams, "zoe", &request, body).await.1, missing);
    }
    for (path, key) in [(CONFIGS, "config_list"), (list, "channel_list")] {
        // Nobody's channel is everybody's.
        assert_eq!(
            channels(&teams, "ann", path, key).await,
            ["nobodys", "ours"]
        );
        let all = ["nobodys", "ours", "theirs"];
        assert_eq!(channels(&teams, "abe", path, key).await, all);
        assert_eq!(channels(&teams, "admin", path, key).await, all);
    }

    // It stays its maker's, whoever changes it.
    teams
        .ok("abe", &format!("PUT {CONFIGS}/ours"), Some(hook("ours")))
        .await;
    refused(&teams, "bob", &format!("GET {CONFIGS}/ours"), None).await;
    let (status, _) = teams.call("bob", &format!("GET {CONFIGS}/no"), None).await;
    assert_eq!(status, 404);
    teams
        .ok("ann", &format!("DELETE {CONFIGS}/ours"), None)
        .await;
}

#[rstest]
#[case::one_in_common("intersect", 200)]
#[case::all_of_the_channel("all", 200)]
#[case::the_same("exact", 403)]
#[tokio::test]
async fn a_channel_opens_for_the_backend_roles_that_the_setting_says(
    #[case] strategy: &str,
    #[case] status: u16,
) {
    let teams = Teams::start().await;
    let make = format!("POST {CONFIGS}");
    teams.ok("ann", &make, Some(hook("ours"))).await;
    teams.set(json!({CHANNELS: true, STRATEGY: strategy})).await;

    let get = format!("GET {CONFIGS}/ours");
    assert_eq!(teams.call("abe", &get, None).await.0, status);
    teams.ok("ann", &get, None).await;
    assert_eq!(
        channels(&teams, "abe", CONFIGS, "config_list").await,
        ["ours"]
    );
}

#[tokio::test]
async fn a_mail_channel_takes_no_server_of_another_team() {
    let teams = Teams::start().await;
    let server = json!({"config_id": "server", "config": {"name": "s", "config_type": "smtp_account",
        "smtp_account": {"host": "localhost", "port": 25, "method": "none", "from_address": "a@example.org"}}});
    let make = format!("POST {CONFIGS}");
    teams.ok("ann", &make, Some(server)).await;
    teams.set(json!({CHANNELS: true})).await;

    let mail = json!({"config_id": "mail", "config": {"name": "m", "config_type": "email",
        "email": {"email_account_id": "server", "recipient_list": [{"recipient": "b@example.org"}]}}});
    let (_, reason) = refused(&teams, "bob", &make, Some(mail.clone())).await;
    assert_eq!(reason, "Permission denied for NotificationConfig server");
    teams.ok("abe", &make, Some(mail)).await;
}
