//! The calls `disk.c` wrote down, and what they leave open.

use std::collections::BTreeSet;

/// One call on a path below the data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub kind: String,
    pub path: String,
}

/// The index's own files, which its commit syncs: until then the WAL holds what they hold.
fn is_index_file(path: &str) -> bool {
    path.contains("/tantivy/")
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// How many syncs `calls` hold.
pub fn synced(calls: &[Call]) -> usize {
    calls.iter().filter(|call| call.kind == "sync").count()
}

/// What a power loss after `calls` could undo: files written and not synced since, and names made or moved in a
/// directory not synced since. A file renamed before its content was synced counts for good.
pub fn unsynced(calls: &[Call]) -> Vec<String> {
    let mut contents = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut early = Vec::new();
    for Call { kind, path } in calls.iter().filter(|call| !is_index_file(&call.path)) {
        match kind.as_str() {
            "write" => {
                contents.insert(path.as_str());
            }
            "sync" => {
                contents.remove(path.as_str());
                names.retain(|name: &&str| parent(name) != path);
            }
            "create" | "to" => {
                names.insert(path.as_str());
            }
            "from" => {
                if contents.remove(path.as_str()) {
                    early.push(format!("{path} was renamed before it was synced"));
                }
                names.remove(path.as_str());
            }
            "unlink" => {
                contents.remove(path.as_str());
                names.remove(path.as_str());
            }
            other => panic!("unknown call {other}"),
        }
    }
    let contents = contents.iter().map(|path| format!("content of {path}"));
    let names = names.iter().map(|path| format!("name of {path}"));
    early.into_iter().chain(contents).chain(names).collect()
}

/// How many WAL segments with records were removed, and those removed without a sync of their index's directory, which
/// ends a commit, after their last record.
pub fn unsafe_removals(calls: &[Call]) -> (usize, Vec<String>) {
    let mut removed = 0;
    let mut early = Vec::new();
    for (at, call) in calls.iter().enumerate() {
        if call.kind != "unlink" || !call.path.contains("/wal/") {
            continue;
        }
        let written = |other: &Call| other.kind == "write" && other.path == call.path;
        let Some(last) = calls[..at].iter().rposition(written) else {
            continue;
        };
        removed += 1;
        let index = format!("{}/tantivy", parent(parent(&call.path)));
        let committed = |other: &Call| other.kind == "sync" && other.path == index;
        if !calls[last..at].iter().any(committed) {
            early.push(call.path.clone());
        }
    }
    (removed, early)
}
