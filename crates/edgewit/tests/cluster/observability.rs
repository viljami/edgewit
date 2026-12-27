//! The saved objects of Dashboards' Observability in a cluster (ADR 0398): every node reads and writes them, and with
//! security on a setting leaves them to those who made them.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const PATH: &str = "/_plugins/_observability/object";

struct People(Cluster);

impl People {
    /// The status and the answer that `user` gets from the node `at`.
    async fn ask(
        &mut self,
        (user, at): (&str, usize),
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> (StatusCode, Value) {
        self.0.auth = Some(secured::login(user));
        let body = body.map(Value::to_string);
        self.0.call(at, method, path, body.as_deref()).await
    }
}

/// The ids and the readers of the objects that `answer` lists.
fn listed(answer: &Value) -> Vec<(&str, bool)> {
    let found = answer["observabilityObjectList"].as_array();
    let found = found.unwrap_or_else(|| panic!("{answer}")).iter();
    let found = found.map(|object| {
        (
            object["objectId"].as_str().unwrap(),
            object["access"].is_array(),
        )
    });
    found.collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn objects_are_left_to_those_who_made_them() {
    let cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let mut people = People(cluster);
    for (at, user) in ["kirk", "uhura"].into_iter().enumerate() {
        let object = json!({"objectId": user, "savedQuery": {"name": "q"}});
        let (status, answer) = people
            .ask((user, at), Method::POST, PATH, Some(&object))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    for at in 0..people.0.nodes.len() {
        let (_, all) = people.ask(("kirk", at), Method::GET, PATH, None).await;
        assert_eq!(listed(&all), [("kirk", false), ("uhura", false)]);
    }

    let own = json!({"persistent": {"opensearch.observability.access.filterBy": "User"}});
    let (status, answer) = people
        .ask(("admin", 0), Method::PUT, "/_cluster/settings", Some(&own))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (_, all) = people.ask(("admin", 0), Method::GET, PATH, None).await;
    assert_eq!(listed(&all), [("kirk", true), ("uhura", true)]);
    let (_, own) = people.ask(("kirk", 0), Method::GET, PATH, None).await;
    assert_eq!(listed(&own), [("kirk", false)]);
    let one = format!("{PATH}/uhura");
    let both = format!("{PATH}?objectIdList=kirk,uhura");
    let changed = json!({"savedQuery": {}});
    for (method, path, body) in [
        (Method::GET, &one, None),
        (Method::GET, &both, None),
        (Method::DELETE, &one, None),
        (Method::DELETE, &both, None),
        (Method::PUT, &one, Some(&changed)),
    ] {
        let (status, answer) = people.ask(("kirk", 0), method, path, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        let reason = "Permission denied for ObservabilityObject uhura";
        assert_eq!(answer["error"]["reason"], reason);
    }
    let (status, answer) = people.ask(("uhura", 0), Method::DELETE, &one, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}
