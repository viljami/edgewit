//! `_plugins/_neural/stats`, and the statistics of learning to rank for each node: which there are, how they are shown, and
//! what is refused. Other tests search meanwhile, so only counts are shown that none of them changes.
//! <https://docs.opensearch.org/3.10/vector-search/api/neural/>

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::call::{call, ok};

const NEURAL: &str = "/_plugins/_neural";

/// `path` is answered with this, with the only node as `NODE`. How long ago nothing happened changes with each minute.
async fn shown(path: &str, node: &str) -> Value {
    let (status, answer) = call("GET", &path.replace("NODE", node), None).await;
    let text = answer.to_string().replace(node, "NODE");
    let mut answer: Value = serde_json::from_str(&text).expect("JSON");
    if let Some(fields) = answer.as_object_mut() {
        fields.remove("cluster_name");
    }
    for part in ["/all_nodes", "/nodes/NODE"] {
        let name = "query.agentic.agentic_query_requests";
        if let Some(ago) = answer.pointer_mut(&format!("{part}/{name}/minutes_since_last_event")) {
            *ago = json!("AGO");
        }
    }
    json!({"status": status.as_u16(), "answer": answer})
}

async fn node() -> String {
    let info = ok("GET", "/_nodes/_local/none", None).await;
    let nodes = info["nodes"].as_object().expect("nodes");
    nodes.keys().next().expect("a node").clone()
}

/// `answer` with 0 for every count, which other tests change while this one runs.
fn uncounted(answer: Value) -> Value {
    match answer {
        Value::Object(fields) => fields
            .into_iter()
            .map(|(name, value)| {
                let is_count = name.ends_with("_count") || name.ends_with("_in_bytes");
                let value = if is_count && value.is_u64() {
                    json!(0)
                } else {
                    uncounted(value)
                };
                (name, value)
            })
            .collect(),
        other => other,
    }
}

async fn turn(on: Value) {
    let settings = json!({"persistent": {"plugins.neural_search.stats_enabled": on}});
    ok("PUT", "/_cluster/settings", Some(&settings.to_string())).await;
}

/// In one test, because the setting is that of the whole cluster.
#[tokio::test]
async fn neural_search_has_numbers() {
    let node = node().await;
    turn(Value::Null).await;
    let mut all = Map::new();
    let off = shown(&format!("{NEURAL}/stats"), &node).await;
    all.insert("off".to_owned(), off);
    turn(json!(true)).await;
    let flat = ok("GET", &format!("{NEURAL}/stats?flat_stat_paths=true"), None).await;
    let names = |part: &str| {
        let part = flat.pointer(part).and_then(Value::as_object);
        let mut names: Vec<&String> = part.expect("a part").keys().collect();
        names.sort_unstable();
        json!(names)
    };
    for (case, part) in [
        ("names, info", "/info".to_owned()),
        ("names, all nodes", "/all_nodes".to_owned()),
        ("names, a node", format!("/nodes/{node}")),
    ] {
        all.insert(case.to_owned(), names(&part));
    }
    let never = "agentic_query_requests";
    for path in [
        format!("/stats/{never},Cluster_Version"),
        format!("/stats/{never}?include_metadata=true&flat_stat_paths=true"),
        "/stats/cluster_version,agentic_context_processors?include_metadata=true".to_owned(),
        format!("/stats/{never}?include_info=false&include_individual_nodes=false"),
        format!("/stats/{never}?include_all_nodes=false"),
        "/stats/sparse_memory_usage?include_metric=false".to_owned(),
        "/stats/cluster_version?include_info=false".to_owned(),
        format!("/NODE/stats/{never}?include_info=false"),
        format!("/node-1/stats/{never}?include_info=false"),
        format!("/aaaaaaaaaaaaaaaaaaaaaa/stats/{never}?include_info=false"),
        "/stats/nope".to_owned(),
        "/stats/nope,a.b".to_owned(),
        "/stats/nope?x=1".to_owned(),
        "/stats?x=1".to_owned(),
        "/stats?include_info=maybe".to_owned(),
        "/stats?timeout=x".to_owned(),
    ] {
        let answer = shown(&format!("{NEURAL}{path}"), &node).await;
        all.insert(path, answer);
    }
    turn(Value::Null).await;
    assert_json_snapshot!(Value::Object(all));
}

#[tokio::test]
async fn learning_to_rank_has_numbers_for_each_node() {
    let node = node().await;
    let mut all = Map::new();
    for path in [
        "/NODE/stats/cache",
        "/_local/stats/cache",
        "/nope/stats/cache",
    ] {
        let answer = shown(&format!("/_plugins/_ltr{path}"), &node).await;
        all.insert(path.to_owned(), uncounted(answer));
    }
    assert_json_snapshot!(Value::Object(all));
}
