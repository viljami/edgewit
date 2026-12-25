//! What templates give an index, without making one: `_index_template/_simulate_index/{index}` and `_simulate[/{name}]`,
//! as OpenSearch 3.10.1 answers them.
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Templates whose names and patterns start with a prefix of their own.
struct Templates(String);

impl Templates {
    /// `one` and the lower `two` for `{p}-*`, a legacy one beside them, a data stream's, and a component.
    async fn create() -> Self {
        let p = unique_name("simulation");
        let templates = [
            (
                "_index_template",
                "one",
                json!({
                    "index_patterns": [format!("{p}-*")], "priority": 5, "template": {
                        "settings": {"number_of_shards": 2}, "aliases": {format!("{p}-all"): {}},
                        "mappings": {"dynamic": false, "properties": {"a": {"type": "keyword"}}},
                    },
                }),
            ),
            (
                "_index_template",
                "two",
                json!({"index_patterns": [format!("{p}-a*")], "priority": 3}),
            ),
            (
                "_index_template",
                "stream",
                json!({"index_patterns": [format!("{p}.logs-*")], "priority": 3, "data_stream": {}}),
            ),
            (
                "_template",
                "old",
                json!({"index_patterns": [format!("{p}-*")], "settings": {"refresh_interval": "3s"}}),
            ),
            (
                "_component_template",
                "part",
                json!({"template": {
                    "settings": {"number_of_shards": 3}, "aliases": {"part": {"filter": {"term": {"a": 1}}}},
                    "mappings": {"properties": {"c": {"type": "text"}}},
                }}),
            ),
        ];
        for (api, name, body) in templates {
            ok(
                "PUT",
                &format!("/{api}/{p}-{name}"),
                Some(&body.to_string()),
            )
            .await;
        }
        Self(p)
    }

    /// The answer of `path` below `_index_template` to `body`, with `{p}` for the prefix in both and the others of its
    /// templates in the order of their names.
    async fn ask(&self, path: &str, body: Option<&Value>) -> String {
        let p = &self.0;
        let path = format!("/_index_template/{}", path.replace("{p}", p));
        let body = body.map(|body| body.to_string().replace("{p}", p));
        let (status, mut answer) = call("POST", &path, body.as_deref()).await;
        if let Some(others) = answer["overlapping"].as_array_mut() {
            others.retain(|other| {
                let name = other["name"].as_str().unwrap();
                name.starts_with(p) || name.starts_with("simulate_")
            });
            others.sort_by_key(|other| other["name"].to_string());
        }
        let text = format!("{} {answer}", status.as_u16()).replace(p, "{p}");
        without_ids(&text)
    }

    async fn delete(self) {
        for (api, name) in [
            ("_index_template", "one"),
            ("_index_template", "two"),
            ("_index_template", "stream"),
            ("_template", "old"),
            ("_component_template", "part"),
        ] {
            ok("DELETE", &format!("/{api}/{}-{name}", self.0), None).await;
        }
    }
}

/// `text` without the random ends of the names that the server gives.
fn without_ids(text: &str) -> String {
    let mut parts = text.split("template_");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let is_name = out.ends_with("simulate_") || out.ends_with("simulate_index_");
        out.push_str("template_");
        let is_id = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
        out.push_str(if is_name {
            part.trim_start_matches(is_id)
        } else {
            part
        });
    }
    out
}

#[tokio::test]
async fn what_an_index_would_get() {
    let templates = Templates::create().await;
    let mut out = Vec::new();
    for index in [
        "{p}-abc",
        "{p}-b",
        "{p}-*",
        "{p}.logs-1",
        "none-{p}",
        "{p}-a,b",
    ] {
        let answer = templates
            .ask(&format!("_simulate_index/{index}"), None)
            .await;
        out.push(format!("{index}: {answer}"));
    }
    templates.delete().await;
    assert_json_snapshot!(out);
}

#[tokio::test]
async fn what_a_new_template_would_give() {
    let templates = Templates::create().await;
    let given = |more: Value| {
        let mut body = json!({"index_patterns": ["{p}-ab*"], "priority": 50});
        for (name, value) in more.as_object().unwrap() {
            body[name] = value.clone();
        }
        body
    };
    let bodies = [
        given(json!({"template": {"settings": {"number_of_replicas": 0}}})),
        given(json!({"index_patterns": ["other-{p}"]})),
        given(json!({"priority": 1})),
        given(json!({"priority": 5})),
        given(json!({"composed_of": ["none"]})),
        given(json!({
            "composed_of": ["{p}-part"],
            "template": {"mappings": {}, "aliases": {"x-{index}": {}, "routed": {"routing": "a"}}},
        })),
        given(json!({"template": {"mappings": {}}})),
        given(json!({"data_stream": {}})),
        json!({"index_patterns": ["_ab*"]}),
    ];
    let mut out = Vec::new();
    for body in &bodies {
        for path in ["_simulate_index/{p}-abc", "_simulate", "_simulate/{p}-one"] {
            out.push(format!(
                "{path} {body}: {}",
                templates.ask(path, Some(body)).await
            ));
        }
    }
    templates.delete().await;
    assert_json_snapshot!(out);
}

#[tokio::test]
async fn stored_templates_and_refusals() {
    let templates = Templates::create().await;
    let body = json!({"index_patterns": ["{p}-ab*"], "priority": 50});
    let mut out = Vec::new();
    for (path, body) in [
        ("_simulate/{p}-one", None),
        ("_simulate/{p}-two", None),
        ("_simulate/{p}-old", None),
        ("_simulate/{p}-*", None),
        ("_simulate", None),
        ("_simulate?create=true", None),
        ("_simulate_index/{p}-abc?cause=x&create=true", None),
        ("_simulate_index/{p}-abc?master_timeout=1s", None),
        ("_simulate_index/{p}-abc?cluster_manager_timeout=1s", None),
        ("_simulate_index/{p}-abc?include_defaults=true", None),
        ("_simulate_index/{p}-abc?cause=x&create=true", Some(&body)),
        ("_simulate_index/{p}-abc?create=x", Some(&body)),
        ("_simulate_index/{p}-abc?timeout=1s", Some(&body)),
    ] {
        out.push(format!("{path}: {}", templates.ask(path, body).await));
    }
    templates.delete().await;
    assert_json_snapshot!(out);
}

/// `{index}` in the name of an alias is the name of the index, in a composable template and in its parts.
#[tokio::test]
async fn aliases_named_after_their_index() {
    let p = unique_name("alias-of");
    let part = json!({"template": {"aliases": {"part-{index}": {}}}});
    ok(
        "PUT",
        &format!("/_component_template/{p}"),
        Some(&part.to_string()),
    )
    .await;
    let template = json!({
        "index_patterns": [format!("{p}-*")], "composed_of": [p], "template": {"aliases": {"{index}-{index}": {}}},
    });
    ok(
        "PUT",
        &format!("/_index_template/{p}"),
        Some(&template.to_string()),
    )
    .await;
    let index = format!("{p}-1");
    put_index(&index, None).await;

    let aliases = ok("GET", &format!("/{index}/_alias"), None).await;

    delete_index_quietly(&index).await;
    ok("DELETE", &format!("/_index_template/{p}"), None).await;
    ok("DELETE", &format!("/_component_template/{p}"), None).await;
    let expected = json!({format!("part-{index}"): {}, format!("{index}-{index}"): {}});
    assert_eq!(aliases[&index]["aliases"], expected);
}
