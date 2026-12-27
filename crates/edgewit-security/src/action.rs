//! Which permission each Edgewit endpoint needs, named as OpenSearch names the transport action behind the same REST
//! endpoint (`indices:data/read/search`, `cluster:monitor/health`, …), so roles written for OpenSearch mean the same
//! here. A path this table does not know needs [`UNCLASSIFIED`], which only roles with every cluster permission have:
//! an endpoint added later without an entry here is closed, not open.
//! <https://docs.opensearch.org/latest/security/access-control/permissions/>

/// The cluster permission an endpoint missing from the table needs.
pub const UNCLASSIFIED: &str = "cluster:admin/edgewit/unclassified";

/// The index permission a write to a missing index also needs, since the write creates it.
pub const CREATE_INDEX: &str = "indices:admin/create";

/// The index permission `_clone`, `_split` and `_shrink` need on the source and on the new index.
pub const RESIZE: &str = "indices:admin/resize";

/// What a request needs before it may run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// A security plugin endpoint (`/_plugins/_security/…`), answered by the security layer itself.
    SecurityApi(Vec<String>),
    /// Permissions to check.
    Check(Required),
}

/// The permissions one request needs. All of them must be granted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Required {
    /// Cluster permissions.
    pub cluster: Vec<&'static str>,
    /// Index permissions: the action and the index expression from the path (names, aliases, patterns, commas).
    pub indices: Vec<(&'static str, String)>,
    /// A write that creates its index when it is missing, which also needs [`CREATE_INDEX`] then.
    pub creates: bool,
    /// Indices named in the body, checked item by item.
    pub body: Option<Body>,
}

/// Requests whose body names indices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// `_bulk`: each operation needs `indices:data/write/bulk[s]` on its index.
    Bulk { default_index: Option<String> },
    /// `_mget`: each document needs `indices:data/read/mget[shard]` on its index.
    Mget { default_index: Option<String> },
    /// `_msearch`: each search needs `indices:data/read/search` on its indices.
    Msearch { default_index: Option<String> },
    /// `_reindex`: search on the source, write on the destination.
    Reindex,
    /// `POST /_aliases`: `indices:admin/aliases` on every index and alias an action names.
    Aliases,
    /// `POST /_data_stream/_modify`: `indices:admin/data_stream/modify` on every stream and index an action names.
    DataStreams,
    /// One alias put by itself: `indices:admin/aliases` on the indices and the alias, which its body may name instead of
    /// the path.
    Alias {
        index: Option<String>,
        name: Option<String>,
    },
    /// `_plugins/_sql`: `indices:data/read/search` on the index the statement reads.
    Sql,
    /// `_plugins/_ppl`: `indices:data/read/search` on the index the query reads.
    Ppl,
}

fn cluster(actions: &[&'static str]) -> Access {
    Access::Check(Required {
        cluster: actions.to_vec(),
        ..Required::default()
    })
}

fn index(action: &'static str, expression: &str) -> Access {
    Access::Check(Required {
        indices: vec![(action, expression.to_owned())],
        ..Required::default()
    })
}

fn write(action: &'static str, expression: &str) -> Access {
    Access::Check(Required {
        indices: vec![(action, expression.to_owned())],
        creates: true,
        ..Required::default()
    })
}

fn body(cluster: &[&'static str], body: Body) -> Access {
    Access::Check(Required {
        cluster: cluster.to_vec(),
        body: Some(body),
        ..Required::default()
    })
}

/// What `method path` needs. `path` is the request path without its query; its segments are percent-decoded here.
#[must_use]
pub fn classify(method: &str, path: &str) -> Access {
    let segments: Vec<String> = path
        .trim_start_matches('/')
        .split('/')
        .map(percent_decode)
        .collect();
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    match segments.as_slice() {
        ["_plugins" | "_opendistro", "_security", rest @ ..] => {
            Access::SecurityApi(rest.iter().map(|part| (*part).to_owned()).collect())
        }
        [""] => cluster(&["cluster:monitor/main"]),
        [first, ..] if first.starts_with('_') && *first != "_all" => system(method, &segments),
        [target] => match method {
            "PUT" => index("indices:admin/create", target),
            "DELETE" => index("indices:admin/delete", target),
            _ => index("indices:admin/get", target),
        },
        [target, endpoint, rest @ ..] => on_index(method, target, endpoint, rest),
        [] => cluster(&[UNCLASSIFIED]),
    }
}

/// Endpoints under `/{index}/…`.
fn on_index(method: &str, target: &str, endpoint: &str, rest: &[&str]) -> Access {
    let default_index = Some(target.to_owned());
    match (endpoint, rest) {
        ("_doc", []) if method == "POST" => write("indices:data/write/index", target),
        ("_doc", [_]) => match method {
            "GET" | "HEAD" => index("indices:data/read/get", target),
            "DELETE" => index("indices:data/write/delete", target),
            _ => write("indices:data/write/index", target),
        },
        ("_source", [_]) => index("indices:data/read/get", target),
        ("_create", [_]) => write("indices:data/write/index", target),
        ("_update", [_]) => write("indices:data/write/update", target),
        // Each batch is a `_bulk` of its own.
        ("_bulk", ["stream"]) => cluster(&["indices:data/write/bulk"]),
        ("_bulk", []) => body(&["indices:data/write/bulk"], Body::Bulk { default_index }),
        ("_otlp", ["v1", "metrics"]) | ("_prometheus", ["api", "v1", "write"]) => {
            metrics::writes(target)
        }
        ("_mget", []) => body(&["indices:data/read/mget"], Body::Mget { default_index }),
        ("_msearch", []) => body(
            &["indices:data/read/msearch"],
            Body::Msearch { default_index },
        ),
        ("_search" | "_count", []) => index("indices:data/read/search", target),
        ("_plugins", ["_asynchronous_search"]) => plugins::asynchronous_search(target),
        ("_rank_eval", []) => index("indices:data/read/rank_eval", target),
        ("_search", ["template"]) => index("indices:data/read/search/template", target),
        ("_msearch", ["template"]) => cluster(&["indices:data/read/msearch/template"]),
        ("_search", ["point_in_time"]) => index("indices:data/read/point_in_time/create", target),
        ("_refresh", []) => index("indices:admin/refresh", target),
        ("_flush", [] | ["synced"]) => index("indices:admin/flush", target),
        ("_close", []) => index("indices:admin/close", target),
        ("_scale", []) => index("indices:admin/scale/search_only", target),
        ("_block", [_]) => index("indices:admin/block/add", target),
        ("_clone" | "_split" | "_shrink", [new]) => Access::Check(Required {
            indices: [target, new].map(|name| (RESIZE, name.to_owned())).to_vec(),
            ..Required::default()
        }),
        ("_open", []) => index("indices:admin/open", target),
        ("_forcemerge", []) => index("indices:admin/forcemerge", target),
        ("_cache", ["clear"]) => index("indices:admin/cache/clear", target),
        ("_stats", [] | [_]) => index("indices:monitor/stats", target),
        ("_segments", []) => index("indices:monitor/segments", target),
        ("_upgrade", []) => index(upgrade(method), target),
        ("_shard_stores", []) => index("indices:monitor/shard_stores", target),
        ("_search_shards", []) => index("indices:admin/shards/search_shards", target),
        ("_recovery", []) => index("indices:monitor/recovery", target),
        ("_mapping", []) if method == "GET" => index("indices:admin/mappings/get", target),
        ("_mapping", []) => index("indices:admin/mapping/put", target),
        ("_mapping", ["field", _]) => index("indices:admin/mappings/fields/get", target),
        ("_settings", [] | [_]) if method == "GET" => index("indices:monitor/settings/get", target),
        ("_setting", [_]) => index("indices:monitor/settings/get", target),
        ("_settings", []) => index("indices:admin/settings/update", target),
        ("_field_caps", []) => index("indices:data/read/field_caps", target),
        ("_analyze", []) => index("indices:admin/analyze", target),
        ("_validate", ["query"]) => index("indices:admin/validate/query", target),
        ("_termvectors", [] | [_]) => index("indices:data/read/tv", target),
        // The request for each document is checked on its index.
        ("_mtermvectors", []) => cluster(&["indices:data/read/mtv"]),
        ("_explain", [_]) => index("indices:data/read/explain", target),
        ("_delete_by_query", []) => index("indices:data/write/delete/byquery", target),
        ("_update_by_query", []) => index("indices:data/write/update/byquery", target),
        ("_alias" | "_aliases", [] | [_]) => aliases_of(method, target, rest.first().copied()),
        ("_rollover", [] | [_]) => index("indices:admin/rollover", target),
        _ => cluster(&[UNCLASSIFIED]),
    }
}

/// `/{index}/_alias[/{name}]`: reading needs the permission on the indices; changing needs it on the indices and on
/// the alias.
fn aliases_of(method: &str, target: &str, alias: Option<&str>) -> Access {
    match method {
        "GET" => index("indices:admin/aliases/get", target),
        "HEAD" => index("indices:admin/aliases/exists", target),
        "DELETE" => Access::Check(Required {
            indices: [Some(target), alias]
                .into_iter()
                .flatten()
                .map(|name| ("indices:admin/aliases", name.to_owned()))
                .collect(),
            ..Required::default()
        }),
        _ => put_alias(Some(target), alias),
    }
}

fn put_alias(index: Option<&str>, name: Option<&str>) -> Access {
    let [index, name] = [index, name].map(|part| part.map(str::to_owned));
    body(&[], Body::Alias { index, name })
}

/// Endpoints whose first segment starts with `_`.
fn system(method: &str, segments: &[&str]) -> Access {
    let reading = matches!(method, "GET" | "HEAD");
    match segments {
        ["_dangling", rest @ ..] => cluster(&[match (method, rest) {
            ("DELETE", _) => "cluster:admin/indices/dangling/delete",
            ("POST", _) => "cluster:admin/indices/dangling/import",
            _ => "cluster:admin/indices/dangling/list",
        }]),
        ["_filecache", "prune"] => cluster(&["cluster:admin/filecache/prune"]),
        ["_blockcache", "prune"] => cluster(&["cluster:admin/blockcache/prune"]),
        ["_nodes", rest @ ..] | ["_cluster", "nodes", rest @ ..] => nodes::action(rest),
        ["_cluster", rest @ ..] => cluster_api::action(method, rest),
        ["_remotestore", "_restore"] => cluster(&["cluster:admin/remotestore/restore"]),
        ["_remotestore", "stats", ..] => cluster(&["cluster:monitor/_remotestore/stats"]),
        ["_remote", "info"] => cluster(&["cluster:monitor/remote/info"]),
        ["_prometheus", "metrics"] => cluster(&["cluster:monitor/prometheus/metrics"]),
        ["_wlm", rest @ ..] => workload::action(method, rest),
        ["_insights", ..] => cluster(&[workload::TOP_QUERIES]),
        ["_rules", rest @ ..] => workload::rules(method, rest),
        ["_list", "wlm_stats", ..] => cluster(&[workload::STATS]),
        ["_cat" | "_list", rest @ ..] => cat(rest),
        ["_template", ..] => templates(method, "template"),
        ["_index_template", rest @ ..] => index_templates(method, rest),
        ["_component_template", ..] => templates(method, "component_template"),
        ["_data_stream", "_modify"] if method == "POST" => body(&[], Body::DataStreams),
        ["_data_stream", rest @ ..] => data_streams(method, rest),
        ["_mapping"] => index("indices:admin/mappings/get", "*"),
        ["_settings", ..] if reading => index("indices:monitor/settings/get", "*"),
        ["_settings"] => index("indices:admin/settings/update", "*"),
        ["_mapping", "field", _] => index("indices:admin/mappings/fields/get", "*"),
        ["_field_caps"] => index("indices:data/read/field_caps", "*"),
        ["_analyze"] => index("indices:admin/analyze", "*"),
        ["_validate", "query"] => index("indices:admin/validate/query", "*"),
        ["_search" | "_count"] => index("indices:data/read/search", "*"),
        ["_rank_eval"] => index("indices:data/read/rank_eval", "*"),
        ["_search", "template"] => index("indices:data/read/search/template", "*"),
        ["_mtermvectors"] => cluster(&["indices:data/read/mtv"]),
        ["_msearch", "template"] => cluster(&["indices:data/read/msearch/template"]),
        ["_render", "template", ..] => cluster(&["indices:data/read/search/template/render"]),
        ["_script_language"] => cluster(&["cluster:admin/script_language/get"]),
        ["_script_context"] => cluster(&["cluster:admin/script_context/get"]),
        ["_scripts", ..] if reading => cluster(&["cluster:admin/script/get"]),
        ["_scripts", ..] if method == "DELETE" => cluster(&["cluster:admin/script/delete"]),
        ["_scripts", ..] => cluster(&["cluster:admin/script/put"]),
        [
            "_search",
            kind @ ("pipeline" | "scroll" | "point_in_time"),
            ..,
        ] => kept(method, kind),
        ["_ingest", "pipeline", rest @ ..] => ingest_pipelines(method, rest),
        ["_synonyms", ..] => synonyms(method),
        ["_ingest", "processor", "grok"] => cluster(&["cluster:admin/ingest/processor/grok/get"]),
        ["_tasks", rest @ ..] => nodes::tasks(method, rest),
        [
            "_reindex" | "_update_by_query" | "_delete_by_query",
            _,
            "_rethrottle",
        ] => cluster(&["cluster:admin/reindex/rethrottle"]),
        ["_refresh"] => index("indices:admin/refresh", "*"),
        ["_flush"] | ["_flush", "synced"] => index("indices:admin/flush", "*"),
        ["_forcemerge"] => index("indices:admin/forcemerge", "*"),
        ["_cache", "clear"] => index("indices:admin/cache/clear", "*"),
        ["_stats", ..] => index("indices:monitor/stats", "*"),
        ["_segments"] => index("indices:monitor/segments", "*"),
        ["_upgrade"] => index(upgrade(method), "*"),
        ["_shard_stores"] => index("indices:monitor/shard_stores", "*"),
        ["_search_shards"] => index("indices:admin/shards/search_shards", "*"),
        ["_recovery"] => index("indices:monitor/recovery", "*"),
        ["_bulk", "stream"] => cluster(&["indices:data/write/bulk"]),
        ["_bulk"] => body(
            &["indices:data/write/bulk"],
            Body::Bulk {
                default_index: None,
            },
        ),
        ["_mget"] => body(
            &["indices:data/read/mget"],
            Body::Mget {
                default_index: None,
            },
        ),
        ["_msearch"] => body(
            &["indices:data/read/msearch"],
            Body::Msearch {
                default_index: None,
            },
        ),
        _ if metrics::take(segments) => metrics::writes(METRICS),
        ["_reindex"] => body(&["indices:data/write/reindex"], Body::Reindex),
        ["_aliases"] if reading => index("indices:admin/aliases/get", "*"),
        ["_aliases"] => body(&[], Body::Aliases),
        ["_alias" | "_aliases", rest @ ..] if !reading => put_alias(None, rest.first().copied()),
        ["_alias", ..] => index("indices:admin/aliases/get", "*"),
        ["_resolve", "index", name] => index("indices:admin/resolve/index", name),
        ["_snapshot", rest @ ..] => snapshots(method, rest),
        ["_plugins", rest @ ..] => plugins::action(method, rest),
        ["_ltr", rest @ ..] => plugins::ltr(method, rest),
        ["_edgewit", target, "_changes"] => index("indices:data/read/changes", target),
        ["_edgewit", "_forward", rest @ ..] => cluster(&[plugins::forwarding(method, rest)]),
        ["_edgewit", ..] => cluster(&["cluster:monitor/main"]),
        // Refused for want of an index before anyone looks at permissions.
        ["_open" | "_close"] => cluster(&[]),
        _ => cluster(&[UNCLASSIFIED]),
    }
}

/// What `/_search/{kind}` keeps between searches.
fn kept(method: &str, kind: &str) -> Access {
    cluster(&[match (kind, method) {
        ("pipeline", "GET" | "HEAD") => "cluster:admin/search/pipeline/get",
        ("pipeline", "DELETE") => "cluster:admin/search/pipeline/delete",
        ("pipeline", _) => "cluster:admin/search/pipeline/put",
        ("scroll", "DELETE") => "indices:data/read/scroll/clear",
        ("scroll", _) => "indices:data/read/scroll",
        (_, "DELETE") => "indices:data/read/point_in_time/delete",
        _ => "indices:data/read/point_in_time/readall",
    }])
}

fn index_templates(method: &str, rest: &[&str]) -> Access {
    match rest {
        ["_simulate_index", _] if method == "POST" => {
            cluster(&["indices:admin/index_template/simulate_index"])
        }
        ["_simulate", ..] if method == "POST" => {
            cluster(&["indices:admin/index_template/simulate"])
        }
        _ => templates(method, "index_template"),
    }
}

fn ingest_pipelines(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (method, rest) {
        (_, [.., "_simulate"]) => "cluster:admin/ingest/pipeline/simulate",
        ("GET" | "HEAD", _) => "cluster:admin/ingest/pipeline/get",
        ("DELETE", _) => "cluster:admin/ingest/pipeline/delete",
        _ => "cluster:admin/ingest/pipeline/put",
    }])
}

fn cat(rest: &[&str]) -> Access {
    match rest {
        // The list of the paths, which shows nothing of the cluster.
        [] => cluster(&[]),
        ["tasks"] => cluster(&["cluster:monitor/tasks/lists"]),
        ["health"] => cluster(&["cluster:monitor/health"]),
        ["nodes"] => cluster(&[
            "cluster:monitor/state",
            "cluster:monitor/nodes/info",
            "cluster:monitor/nodes/stats",
        ]),
        ["plugins"] => cluster(&["cluster:monitor/nodes/info"]),
        ["nodeattrs"] => cluster(&["cluster:monitor/state", "cluster:monitor/nodes/info"]),
        ["fielddata", ..] => cluster(&["cluster:monitor/nodes/stats"]),
        ["master" | "cluster_manager"] => cluster(&["cluster:monitor/state"]),
        ["allocation", ..] => cluster(&["cluster:monitor/state", "cluster:monitor/nodes/stats"]),
        ["pending_tasks"] => cluster(&["cluster:monitor/task"]),
        ["thread_pool", ..] => {
            cluster(&["cluster:monitor/nodes/info", "cluster:monitor/nodes/stats"])
        }
        ["repositories"] => cluster(&["cluster:admin/repository/get"]),
        ["snapshots", ..] => cluster(&["cluster:admin/snapshot/get"]),
        ["segments"] => index("indices:monitor/segments", "*"),
        ["segments", target] => index("indices:monitor/segments", target),
        ["segment_replication"] => index("indices:monitor/segment_replication", "*"),
        ["segment_replication", target] => index("indices:monitor/segment_replication", target),
        ["pit_segments"] | ["pit_segments", "_all"] => {
            cluster(&["indices:monitor/point_in_time/segments"])
        }
        ["recovery"] => index("indices:monitor/recovery", "*"),
        ["recovery", target] => index("indices:monitor/recovery", target),
        ["templates", ..] => cluster(&[
            "indices:admin/template/get",
            "indices:admin/index_template/get",
        ]),
        ["indices" | "shards"] => index("indices:monitor/stats", "*"),
        ["indices" | "shards", target] => index("indices:monitor/stats", target),
        ["count"] => index("indices:data/read/search", "*"),
        ["count", target] => index("indices:data/read/search", target),
        ["aliases", ..] => index("indices:admin/aliases/get", "*"),
        _ => cluster(&[UNCLASSIFIED]),
    }
}

/// `_upgrade`, and what it would do.
fn upgrade(method: &str) -> &'static str {
    if method == "POST" {
        "indices:admin/upgrade"
    } else {
        "indices:monitor/upgrade"
    }
}

/// `/_synonyms`, which only Edgewit has (ADR 0161).
fn synonyms(method: &str) -> Access {
    cluster(&[match method {
        "GET" | "HEAD" => "cluster:admin/synonyms/get",
        "DELETE" => "cluster:admin/synonyms/delete",
        _ => "cluster:admin/synonyms/put",
    }])
}

fn templates(method: &str, kind: &str) -> Access {
    let action = match (method, kind) {
        ("GET" | "HEAD", "template") => "indices:admin/template/get",
        ("DELETE", "template") => "indices:admin/template/delete",
        (_, "template") => "indices:admin/template/put",
        ("GET" | "HEAD", "component_template") => "cluster:admin/component_template/get",
        ("DELETE", "component_template") => "cluster:admin/component_template/delete",
        (_, "component_template") => "cluster:admin/component_template/put",
        ("GET" | "HEAD", _) => "indices:admin/index_template/get",
        ("DELETE", _) => "indices:admin/index_template/delete",
        _ => "indices:admin/index_template/put",
    };
    cluster(&[action])
}

/// `/_data_stream[/{name}][/_stats]`: permissions on the streams' names.
fn data_streams(method: &str, rest: &[&str]) -> Access {
    match (method, rest) {
        (_, ["_stats"]) => index("indices:monitor/data_stream/stats", "*"),
        (_, [name, "_stats"]) => index("indices:monitor/data_stream/stats", name),
        ("PUT", [name]) => index("indices:admin/data_stream/create", name),
        ("DELETE", [name]) => index("indices:admin/data_stream/delete", name),
        (_, [name]) => index("indices:admin/data_stream/get", name),
        _ => index("indices:admin/data_stream/get", "*"),
    }
}

fn snapshots(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        (["_status"] | [_, "_status"] | [_, _, "_status"] | [_, _, _, "_status"], "GET") => {
            "cluster:admin/snapshot/status"
        }
        ([] | [_], "GET" | "HEAD") => "cluster:admin/repository/get",
        ([_], "DELETE") => "cluster:admin/repository/delete",
        ([_], _) => "cluster:admin/repository/put",
        ([_, "_cleanup"], "POST") => "cluster:admin/repository/_cleanup",
        ([_, "_verify"], "POST") => "cluster:admin/repository/verify",
        ([_, _, "_clone", _], "PUT") => "cluster:admin/snapshot/clone",
        ([_, _], "GET" | "HEAD") => "cluster:admin/snapshot/get",
        ([_, _], "DELETE") => "cluster:admin/snapshot/delete",
        ([_, _], _) => "cluster:admin/snapshot/create",
        ([_, _, "_restore"], _) => {
            // OpenSearch's `manage_snapshots` role pairs the restore with creating and writing indices.
            return Access::Check(Required {
                cluster: vec!["cluster:admin/snapshot/restore"],
                indices: vec![
                    ("indices:admin/create", "*".to_owned()),
                    ("indices:data/write/index", "*".to_owned()),
                ],
                ..Required::default()
            });
        }
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

/// `%XX` escapes decoded; an invalid escape or invalid UTF-8 stays as it was.
#[must_use]
pub fn percent_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| segment.to_owned())
}

mod cluster_api;
mod metrics;
mod nodes;
mod plugins;
mod workload;
pub use metrics::METRICS;

#[cfg(test)]
mod tests;
