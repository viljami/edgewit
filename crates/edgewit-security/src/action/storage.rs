//! What a request on the files of the nodes and on the stored scripts needs.

use super::{Access, UNCLASSIFIED, cluster};

/// A request on dangling indices, on the caches of files and blocks, or on a remote store.
pub(super) fn action(method: &str, segments: &[&str]) -> Access {
    cluster(&[match (method, segments) {
        ("DELETE", ["_dangling", ..]) => "cluster:admin/indices/dangling/delete",
        ("POST", ["_dangling", ..]) => "cluster:admin/indices/dangling/import",
        (_, ["_dangling", ..]) => "cluster:admin/indices/dangling/list",
        (_, ["_filecache", "prune"]) => "cluster:admin/filecache/prune",
        (_, ["_blockcache", "prune"]) => "cluster:admin/blockcache/prune",
        (_, ["_remotestore", "_restore"]) => "cluster:admin/remotestore/restore",
        (_, ["_remotestore", "stats", ..]) => "cluster:monitor/_remotestore/stats",
        (_, ["_remotestore", "metadata", ..]) => "cluster:admin/remote_store/metadata",
        _ => UNCLASSIFIED,
    }])
}

/// A request on the stored scripts.
pub(super) fn scripts(method: &str, path: &[&str]) -> &'static str {
    match (path, method) {
        (["painless", "_execute"], _) => "cluster:admin/scripts/painless/execute",
        (["painless", "_context"], _) => "cluster:admin/scripts/painless/context",
        (_, "GET" | "HEAD") => "cluster:admin/script/get",
        (_, "DELETE") => "cluster:admin/script/delete",
        _ => "cluster:admin/script/put",
    }
}
