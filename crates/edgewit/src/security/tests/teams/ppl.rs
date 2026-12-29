//! Monitors that ask with PPL see what their writer may see (ADR 0459).

use std::time::{Duration, Instant};

use super::*;

const READER: &str = r#"
reader:
  cluster_permissions: ['*']
  index_permissions:
    - {index_patterns: ['logs'], allowed_actions: ['*'], dls: '{"term": {"level": "error"}}', fls: ['~secret']}
"#;

const READER_MAPPING: &str = "
all_access: {backend_roles: [admin]}
reader: {users: [ann]}
";

/// A node where `ann` may read only the errors in `logs`, without the field `secret`, and nothing in `other`.
async fn start() -> Teams {
    let extra = [
        ("internal_users.yml", file("internalusers", USERS)),
        ("roles.yml", file("roles", READER)),
        ("roles_mapping.yml", file("rolesmapping", READER_MAPPING)),
    ];
    let teams = Teams(fixture_with(&extra, |_| None).with_monitors());
    for (request, level) in [
        ("logs/_doc/1", "error"),
        ("logs/_doc/2", "ok"),
        ("other/_doc/1", "error"),
    ] {
        let document = json!({"level": level, "secret": "s"});
        let request = format!("PUT /{request}?refresh=true");
        teams.ok("admin", &request, Some(document)).await;
    }
    teams
}

fn rows_of(index: &str) -> Value {
    json!({
        "type": "monitor", "name": "rows", "monitor_type": "ppl_monitor", "enabled": true,
        "schedule": {"period": {"interval": 1, "unit": "SECONDS"}},
        "inputs": [{"ppl_input": {"query": format!("source={index}")}}],
        "triggers": [{"ppl_trigger": {
            "id": "t", "name": "any", "severity": "1",
            "type": "number_of_results", "num_results_condition": ">", "num_results_value": 0,
        }}],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_finds_only_what_its_writer_may_read() {
    let teams = start().await;
    let make = format!("POST {MONITORS}");
    teams.ok("ann", &make, Some(rows_of("logs"))).await;
    let since = Instant::now();
    let alerts = loop {
        let alerts = teams.alerts("admin").await;
        if !alerts.is_empty() {
            break alerts;
        }
        assert!(since.elapsed() < Duration::from_secs(20), "no alert");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(alerts[0]["query_results"], json!([{"level": "error"}]));
}

#[tokio::test]
async fn a_monitor_of_an_index_that_its_writer_may_not_read_is_refused() {
    let teams = start().await;
    let make = format!("POST {MONITORS}");
    let (status, answer) = teams.call("ann", &make, Some(rows_of("other"))).await;
    assert_eq!(status, 400, "{answer}");
    let reason = text(&answer["error"]["reason"]);
    assert!(
        reason.starts_with(
            "PPL Query validation failed: no permissions for [indices:data/read/search"
        ),
        "{reason}"
    );
}
