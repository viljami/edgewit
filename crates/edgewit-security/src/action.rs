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
        [first, ..] if first.starts_with('_') => system(method, &segments),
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
        ("_create", [_]) => write("indices:data/write/index", target),
        ("_update", [_]) => write("indices:data/write/update", target),
        ("_bulk", []) => body(&["indices:data/write/bulk"], Body::Bulk { default_index }),
        ("_mget", []) => body(&["indices:data/read/mget"], Body::Mget { default_index }),
        ("_msearch", []) => body(
            &["indices:data/read/msearch"],
            Body::Msearch { default_index },
        ),
        ("_search" | "_count", []) => index("indices:data/read/search", target),
        ("_search", ["point_in_time"]) => index("indices:data/read/point_in_time/create", target),
        ("_refresh", []) => index("indices:admin/refresh", target),
        ("_flush", []) => index("indices:admin/flush", target),
        ("_close", []) => index("indices:admin/close", target),
        ("_block", [_]) => index("indices:admin/block/add", target),
        ("_clone" | "_split" | "_shrink", [new]) => Access::Check(Required {
            indices: [target, new].map(|name| (RESIZE, name.to_owned())).to_vec(),
            ..Required::default()
        }),
        ("_open", []) => index("indices:admin/open", target),
        ("_forcemerge", []) => index("indices:admin/forcemerge", target),
        ("_cache", ["clear"]) => index("indices:admin/cache/clear", target),
        ("_stats", [] | [_]) => index("indices:monitor/stats", target),
        ("_recovery", []) => index("indices:monitor/recovery", target),
        ("_mapping", []) if method == "GET" => index("indices:admin/mappings/get", target),
        ("_mapping", []) => index("indices:admin/mapping/put", target),
        ("_settings", [] | [_]) if method == "GET" => index("indices:monitor/settings/get", target),
        ("_settings", []) => index("indices:admin/settings/update", target),
        ("_field_caps", []) => index("indices:data/read/field_caps", target),
        ("_analyze", []) => index("indices:admin/analyze", target),
        ("_validate", ["query"]) => index("indices:admin/validate/query", target),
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
        _ => {
            let mut indices = vec![("indices:admin/aliases", target.to_owned())];
            if let Some(alias) = alias {
                indices.push(("indices:admin/aliases", alias.to_owned()));
            }
            Access::Check(Required {
                indices,
                ..Required::default()
            })
        }
    }
}

/// Endpoints whose first segment starts with `_`.
fn system(method: &str, segments: &[&str]) -> Access {
    let reading = matches!(method, "GET" | "HEAD");
    match segments {
        ["_cluster", "settings"] if reading => cluster(&["cluster:monitor/state"]),
        ["_cluster", "state", ..] => cluster(&["cluster:monitor/state"]),
        ["_cluster", "health", ..] => cluster(&["cluster:monitor/health"]),
        ["_cluster", "stats", ..] => cluster(&["cluster:monitor/stats"]),
        ["_cluster", "allocation", "explain"] => cluster(&["cluster:monitor/allocation/explain"]),
        ["_cluster", "reroute"] => cluster(&["cluster:admin/reroute"]),
        ["_remotestore", "_restore"] => cluster(&["cluster:admin/remotestore/restore"]),
        ["_remotestore", "stats", ..] => cluster(&["cluster:monitor/_remotestore/stats"]),
        ["_cluster", "pending_tasks"] => cluster(&["cluster:monitor/task"]),
        ["_remote", "info"] => cluster(&["cluster:monitor/remote/info"]),
        ["_cluster", "settings"] => cluster(&["cluster:admin/settings/update"]),
        ["_cluster", "voting_config_exclusions"] if method == "DELETE" => {
            cluster(&["cluster:admin/voting_config/clear_exclusions"])
        }
        ["_cluster", "voting_config_exclusions"] => {
            cluster(&["cluster:admin/voting_config/add_exclusions"])
        }
        ["_nodes", rest @ ..] if rest.contains(&"stats") => {
            cluster(&["cluster:monitor/nodes/stats"])
        }
        ["_nodes", ..] => cluster(&["cluster:monitor/nodes/info"]),
        ["_prometheus", "metrics"] => cluster(&["cluster:monitor/prometheus/metrics"]),
        ["_cat", rest @ ..] => cat(rest),
        ["_template", ..] => templates(method, "template"),
        ["_index_template", ..] => templates(method, "index_template"),
        ["_component_template", ..] => templates(method, "component_template"),
        ["_data_stream", rest @ ..] => data_streams(method, rest),
        ["_mapping"] => index("indices:admin/mappings/get", "*"),
        ["_field_caps"] => index("indices:data/read/field_caps", "*"),
        ["_analyze"] => index("indices:admin/analyze", "*"),
        ["_validate", "query"] => index("indices:admin/validate/query", "*"),
        ["_search" | "_count"] => index("indices:data/read/search", "*"),
        ["_search", "scroll", ..] if method == "DELETE" => {
            cluster(&["indices:data/read/scroll/clear"])
        }
        ["_search", "scroll", ..] => cluster(&["indices:data/read/scroll"]),
        ["_search", "point_in_time", ..] if method == "DELETE" => {
            cluster(&["indices:data/read/point_in_time/delete"])
        }
        ["_search", "point_in_time", ..] => cluster(&["indices:data/read/point_in_time/readall"]),
        ["_ingest", "pipeline", .., "_simulate"] => {
            cluster(&["cluster:admin/ingest/pipeline/simulate"])
        }
        ["_ingest", "pipeline", ..] if reading => cluster(&["cluster:admin/ingest/pipeline/get"]),
        ["_ingest", "pipeline", ..] if method == "DELETE" => {
            cluster(&["cluster:admin/ingest/pipeline/delete"])
        }
        ["_ingest", "pipeline", ..] => cluster(&["cluster:admin/ingest/pipeline/put"]),
        ["_synonyms", ..] => synonyms(method),
        ["_ingest", "processor", "grok"] => cluster(&["cluster:admin/ingest/processor/grok/get"]),
        ["_tasks"] => cluster(&["cluster:monitor/tasks/lists"]),
        ["_tasks", "_cancel"] | ["_tasks", _, "_cancel"] => {
            cluster(&["cluster:admin/tasks/cancel"])
        }
        ["_tasks", _] => cluster(&["cluster:monitor/task/get"]),
        ["_refresh"] => index("indices:admin/refresh", "*"),
        ["_flush"] => index("indices:admin/flush", "*"),
        ["_forcemerge"] => index("indices:admin/forcemerge", "*"),
        ["_cache", "clear"] => index("indices:admin/cache/clear", "*"),
        ["_stats", ..] => index("indices:monitor/stats", "*"),
        ["_recovery"] => index("indices:monitor/recovery", "*"),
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
        ["_reindex"] => body(&["indices:data/write/reindex"], Body::Reindex),
        ["_aliases"] if reading => index("indices:admin/aliases/get", "*"),
        ["_aliases"] => body(&[], Body::Aliases),
        ["_plugins", "_sql"] => body(&["cluster:admin/opensearch/ql/sql/query"], Body::Sql),
        ["_plugins", "_ppl"] => body(&["cluster:admin/opensearch/ppl"], Body::Ppl),
        ["_plugins", "_sql", "close"] => cluster(&["cluster:admin/opensearch/ql/sql/query"]),
        ["_alias", ..] => index("indices:admin/aliases/get", "*"),
        ["_resolve", "index", name] => index("indices:admin/resolve/index", name),
        ["_snapshot", rest @ ..] => snapshots(method, rest),
        ["_plugins", "_ism", rest @ ..] => ism(method, rest),
        ["_plugins", "_rollup", "jobs", rest @ ..] => rollups(method, rest),
        ["_plugins", "_sm", "policies", rest @ ..] => snapshot_management(method, rest),
        ["_plugins", "_notifications", rest @ ..] => notifications(method, rest),
        ["_plugins", "_replication", rest @ ..] => replication(rest),
        ["_edgewit", target, "_changes"] => index("indices:data/read/changes", target),
        ["_edgewit", "_forward", rest @ ..] => cluster(&[forwarding(method, rest)]),
        ["_edgewit", ..] => cluster(&["cluster:monitor/main"]),
        _ => cluster(&[UNCLASSIFIED]),
    }
}

fn cat(rest: &[&str]) -> Access {
    match rest {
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
        (["_status"] | [_, "_status"] | [_, _, "_status"], "GET") => {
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

fn ism(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        (["policies"], _) => "cluster:admin/opendistro/ism/policy/search",
        (["policies", _], "GET" | "HEAD") => "cluster:admin/opendistro/ism/policy/get",
        (["policies", _], "DELETE") => "cluster:admin/opendistro/ism/policy/delete",
        (["policies", _], _) => "cluster:admin/opendistro/ism/policy/write",
        (["add", ..], _) => "cluster:admin/opendistro/ism/managedindex/add",
        (["remove", ..], _) => "cluster:admin/opendistro/ism/managedindex/remove",
        (["explain", ..], _) => "cluster:admin/opendistro/ism/managedindex/explain",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

fn rollups(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        ([], _) => "cluster:admin/opendistro/rollup/search",
        ([_], "GET" | "HEAD") => "cluster:admin/opendistro/rollup/get",
        ([_], "DELETE") => "cluster:admin/opendistro/rollup/delete",
        ([_], _) => "cluster:admin/opendistro/rollup/index",
        ([_, "_start"], _) => "cluster:admin/opendistro/rollup/start",
        ([_, "_stop"], _) => "cluster:admin/opendistro/rollup/stop",
        ([_, "_explain"], _) => "cluster:admin/opendistro/rollup/explain",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

fn snapshot_management(method: &str, rest: &[&str]) -> Access {
    let action = match (rest, method) {
        ([], _) => "cluster:admin/opensearch/snapshot_management/policy/search",
        ([_], "GET" | "HEAD") => "cluster:admin/opensearch/snapshot_management/policy/get",
        ([_], "DELETE") => "cluster:admin/opensearch/snapshot_management/policy/delete",
        ([_], _) => "cluster:admin/opensearch/snapshot_management/policy/write",
        ([_, "_start"], _) => "cluster:admin/opensearch/snapshot_management/policy/start",
        ([_, "_stop"], _) => "cluster:admin/opensearch/snapshot_management/policy/stop",
        ([_, "_explain"], _) => "cluster:admin/opensearch/snapshot_management/policy/explain",
        _ => UNCLASSIFIED,
    };
    cluster(&[action])
}

/// The replication plugin's actions: on a follower index (ADR 0087) and on the auto-follow rules (ADR 0089).
fn replication(rest: &[&str]) -> Access {
    let action = match rest {
        ["_autofollow"] => {
            return cluster(&["cluster:admin/plugins/replication/autofollow/update"]);
        }
        ["autofollow_stats"] => {
            return cluster(&["indices:admin/plugins/replication/autofollow/stats"]);
        }
        ["follower_stats"] => {
            return cluster(&["indices:admin/plugins/replication/follower/stats"]);
        }
        ["leader_stats"] => return cluster(&["indices:admin/plugins/replication/index/stats"]),
        [_, "_start"] => "indices:admin/plugins/replication/index/start",
        [_, "_pause"] => "indices:admin/plugins/replication/index/pause",
        [_, "_resume"] => "indices:admin/plugins/replication/index/resume",
        [_, "_stop"] => "indices:admin/plugins/replication/index/stop",
        [_, "_status"] => "indices:admin/plugins/replication/index/status_check",
        _ => return cluster(&[UNCLASSIFIED]),
    };
    index(action, rest[0])
}

fn notifications(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (method, rest) {
        ("GET" | "HEAD", ["configs", ..]) => "cluster:admin/opensearch/notifications/configs/get",
        ("POST", ["configs"]) => "cluster:admin/opensearch/notifications/configs/create",
        ("PUT", ["configs", _]) => "cluster:admin/opensearch/notifications/configs/update",
        ("DELETE", ["configs", ..]) => "cluster:admin/opensearch/notifications/configs/delete",
        (_, ["features"]) => "cluster:admin/opensearch/notifications/features",
        (_, ["channels"]) => "cluster:admin/opensearch/notifications/channels/get",
        (_, ["feature", "test", _]) => "cluster:admin/opensearch/notifications/test_message",
        _ => UNCLASSIFIED,
    }])
}

/// Edgewit's own forwarding rules (ADR 0129); a rule's indices are checked where its body is read.
fn forwarding(method: &str, rest: &[&str]) -> &'static str {
    match (method, rest) {
        ("GET" | "HEAD", _) => "cluster:admin/edgewit/forward/get",
        ("DELETE", _) => "cluster:admin/edgewit/forward/delete",
        (_, [_, "_pause"]) => "cluster:admin/edgewit/forward/pause",
        (_, [_, "_resume"]) => "cluster:admin/edgewit/forward/resume",
        _ => "cluster:admin/edgewit/forward/put",
    }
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

#[cfg(test)]
mod tests;
