//! The columns of each `_cat` API, in OpenSearch's order, with the short names and descriptions its `help` lists.

use std::sync::LazyLock;

use super::table::{Column, Table};

/// The tables with a column for each counter of `_stats`.
pub(super) static INDICES: LazyLock<Table> =
    LazyLock::new(|| read("indices", include_str!("columns/indices.txt")));
pub(super) static NODES: LazyLock<Table> =
    LazyLock::new(|| read("nodes", include_str!("columns/nodes.txt")));
pub(super) static SHARDS: LazyLock<Table> =
    LazyLock::new(|| read("shards", include_str!("columns/shards.txt")));

/// The table of `api` whose columns `text` lists: each a line of its name, its side, its short names, what it shows,
/// and where `_stats` has it.
fn read(api: &'static str, text: &'static str) -> Table {
    let lines = text.lines().filter(|line| !line.starts_with('#'));
    let columns = lines.map(|line| {
        let mut parts = line.split('|').map(str::trim);
        let mut part = || parts.next().unwrap_or_default();
        let (name, side, short, about, place) = (part(), part(), part(), part(), part());
        let column = if side.starts_with('>') {
            Column::right(name, short, about)
        } else {
            Column::left(name, short, about)
        };
        let column = if side.ends_with('-') {
            column.hidden()
        } else {
            column
        };
        column.at(place)
    });
    Table::of(api, columns.collect::<Vec<_>>().leak())
}

pub(super) const HEALTH: Table = Table {
    api: "health",
    columns: &[
        Column::left("epoch", "t,time", "seconds since 1970-01-01 00:00:00"),
        Column::left("timestamp", "ts,hms,hhmmss", "time in HH:MM:SS"),
        Column::left("cluster", "cl", "cluster name"),
        Column::left("status", "st", "health status"),
        Column::right("node.total", "nt,nodeTotal", "total number of nodes"),
        Column::right(
            "node.data",
            "nd,nodeData",
            "number of nodes that can store data",
        ),
        Column::right(
            "discovered_cluster_manager",
            "dcm,dm,discovered_master",
            "cluster manager is discovered or not",
        ),
        Column::right(
            "shards",
            "t,sh,shards.total,shardsTotal",
            "total number of shards",
        ),
        Column::right(
            "pri",
            "p,shards.primary,shardsPrimary",
            "number of primary shards",
        ),
        Column::right(
            "relo",
            "r,shards.relocating,shardsRelocating",
            "number of relocating nodes",
        ),
        Column::right(
            "init",
            "i,shards.initializing,shardsInitializing",
            "number of initializing nodes",
        ),
        Column::right(
            "unassign",
            "u,shards.unassigned,shardsUnassigned",
            "number of unassigned shards",
        ),
        Column::right(
            "pending_tasks",
            "pt,pendingTasks",
            "number of pending tasks",
        ),
        Column::right(
            "max_task_wait_time",
            "mtwt,maxTaskWaitTime",
            "wait time of longest task pending",
        ),
        Column::right(
            "active_shards_percent",
            "asp,activeShardsPercent",
            "active number of shards in percent",
        ),
    ],
};

pub(super) const COUNT: Table = Table {
    api: "count",
    columns: &[
        Column::left("epoch", "t,time", "seconds since 1970-01-01 00:00:00"),
        Column::left("timestamp", "ts,hms,hhmmss", "time in HH:MM:SS"),
        Column::left("count", "dc,docs.count,docsCount", "the document count"),
    ],
};

pub(super) const ALIASES: Table = Table {
    api: "aliases",
    columns: &[
        Column::left("alias", "a", "alias name"),
        Column::left("index", "i,idx", "index alias points to"),
        Column::left("filter", "f,fi", "filter"),
        Column::left("routing.index", "ri,routingIndex", "index routing"),
        Column::left("routing.search", "rs,routingSearch", "search routing"),
        Column::left("is_write_index", "w,isWriteIndex", "write index"),
    ],
};

pub(super) const CLUSTER_MANAGER: Table = Table {
    api: "cluster_manager",
    columns: &[
        Column::left("id", "", "node id"),
        Column::left("host", "h", "host name"),
        Column::left("ip", "", "ip address"),
        Column::left("node", "n", "node name"),
    ],
};

pub(super) const PENDING_TASKS: Table = Table {
    api: "pending_tasks",
    columns: &[
        Column::right("insertOrder", "o", "task insertion order"),
        Column::right("timeInQueue", "t", "how long task has been in queue"),
        Column::left("priority", "p", "task priority"),
        Column::left("source", "s", "task source"),
    ],
};

pub(super) const THREAD_POOL: Table = Table {
    api: "thread_pool",
    columns: &[
        Column::left("node_name", "nn", "node name"),
        Column::left("name", "n", "thread pool name"),
        Column::right("active", "a", "number of active threads"),
        Column::right("queue", "q", "number of tasks currently in queue"),
        Column::right("rejected", "r", "number of rejected tasks"),
    ],
};

pub(super) const REPOSITORIES: Table = Table {
    api: "repositories",
    columns: &[
        Column::left("id", "id,repoId", "unique repository id"),
        Column::left("type", "t,type", "repository type"),
    ],
};

pub(super) const SNAPSHOTS: Table = Table {
    api: "snapshots",
    columns: &[
        Column::left("id", "id,snapshot", "unique snapshot"),
        Column::left("status", "s,status", "snapshot name"),
        Column::left(
            "start_epoch",
            "ste,startEpoch",
            "start time in seconds since 1970-01-01 00:00:00",
        ),
        Column::left("start_time", "sti,startTime", "start time in HH:MM:SS"),
        Column::left(
            "end_epoch",
            "ete,endEpoch",
            "end time in seconds since 1970-01-01 00:00:00",
        ),
        Column::left("end_time", "eti,endTime", "end time in HH:MM:SS"),
        Column::right("duration", "dur,duration", "duration"),
        Column::right("indices", "i,indices", "number of indices"),
        Column::right(
            "successful_shards",
            "ss,successful_shards",
            "number of successful shards",
        ),
        Column::right(
            "failed_shards",
            "fs,failed_shards",
            "number of failed shards",
        ),
        Column::right("total_shards", "ts,total_shards", "number of total shards"),
    ],
};

pub(super) const ALLOCATION: Table = Table {
    api: "allocation",
    columns: &[
        Column::right("shards", "s", "number of shards on node"),
        Column::right(
            "disk.indices",
            "di,diskIndices",
            "disk used by OpenSearch indices",
        ),
        Column::right(
            "disk.used",
            "du,diskUsed",
            "disk used (total, not just OpenSearch)",
        ),
        Column::right("disk.avail", "da,diskAvail", "disk available"),
        Column::right(
            "disk.total",
            "dt,diskTotal",
            "total capacity of all volumes",
        ),
        Column::right("disk.percent", "dp,diskPercent", "percent disk used"),
        Column::left("host", "h", "host of node"),
        Column::left("ip", "", "ip of node"),
        Column::left("node", "n", "name of node"),
    ],
};

pub(super) const NODEATTRS: Table = Table {
    api: "nodeattrs",
    columns: &[
        Column::left("node", "name", "node name"),
        Column::left("id", "id,nodeId", "unique node id").hidden(),
        Column::left("host", "h", "host name"),
        Column::left("ip", "i", "ip address"),
        Column::left("port", "po", "bound transport port").hidden(),
        Column::left("attr", "attr.name", "attribute description"),
        Column::left("value", "attr.value", "attribute value"),
    ],
};

pub(super) const FIELDDATA: Table = Table {
    api: "fielddata",
    columns: &[
        Column::left("id", "", "node id"),
        Column::left("host", "h", "host name"),
        Column::left("ip", "", "ip address"),
        Column::left("node", "n", "node name"),
        Column::left("field", "f", "field name"),
        Column::right("size", "s", "field data usage"),
    ],
};

pub(super) const SEGMENTS: Table = Table {
    api: "segments",
    columns: &[
        Column::left("index", "i,idx", "index name"),
        Column::left("shard", "s,sh", "shard name"),
        Column::left("prirep", "p,pr,primaryOrReplica", "primary or replica"),
        Column::left("ip", "", "ip of node where it lives"),
        Column::left("segment", "seg", "segment name"),
        Column::right("generation", "g,gen", "segment generation"),
        Column::right("docs.count", "dc,docsCount", "number of docs in segment"),
        Column::right(
            "docs.deleted",
            "dd,docsDeleted",
            "number of deleted docs in segment",
        ),
        Column::right("size", "si", "segment size in bytes"),
        Column::right("size.memory", "sm,sizeMemory", "segment memory in bytes"),
        Column::left("committed", "ic,isCommitted", "is segment committed"),
        Column::left("searchable", "is,isSearchable", "is segment searched"),
        Column::left("version", "v,ver", "version"),
        Column::left("compound", "ico,isCompound", "is segment compound"),
    ],
};

/// Those of [`SEGMENTS`], and the node.
pub(super) const PIT_SEGMENTS: Table = Table {
    api: "pit_segments",
    columns: &[
        Column::left("index", "i,idx", "index name"),
        Column::left("shard", "s,sh", "shard name"),
        Column::left("prirep", "p,pr,primaryOrReplica", "primary or replica"),
        Column::left("ip", "", "ip of node where it lives"),
        Column::left("id", "", "unique id of node where it lives").hidden(),
        Column::left("segment", "seg", "segment name"),
        Column::right("generation", "g,gen", "segment generation"),
        Column::right("docs.count", "dc,docsCount", "number of docs in segment"),
        Column::right(
            "docs.deleted",
            "dd,docsDeleted",
            "number of deleted docs in segment",
        ),
        Column::right("size", "si", "segment size in bytes"),
        Column::right("size.memory", "sm,sizeMemory", "segment memory in bytes"),
        Column::left("committed", "ic,isCommitted", "is segment committed"),
        Column::left("searchable", "is,isSearchable", "is segment searched"),
        Column::left("version", "v,ver", "version"),
        Column::left("compound", "ico,isCompound", "is segment compound"),
    ],
};

pub(super) const RECOVERY: Table = Table {
    api: "recovery",
    columns: &[
        Column::left("index", "i,idx", "index name"),
        Column::left("shard", "s,sh", "shard name"),
        Column::left("time", "t,ti", "recovery time"),
        Column::left("type", "ty", "recovery type"),
        Column::left("stage", "st", "recovery stage"),
        Column::left("source_host", "shost", "source host"),
        Column::left("source_node", "snode", "source node name"),
        Column::left("target_host", "thost", "target host"),
        Column::left("target_node", "tnode", "target node name"),
        Column::left("repository", "rep", "repository"),
        Column::left("snapshot", "snap", "snapshot"),
        Column::left("files", "f", "number of files to recover"),
        Column::left("files_recovered", "fr", "files recovered"),
        Column::left("files_percent", "fp", "percent of files recovered"),
        Column::left("files_total", "tf", "total number of files"),
        Column::left("bytes", "b", "number of bytes to recover"),
        Column::left("bytes_recovered", "br", "bytes recovered"),
        Column::left("bytes_percent", "bp", "percent of bytes recovered"),
        Column::left("bytes_total", "tb", "total number of bytes"),
        Column::left("translog_ops", "to", "number of translog ops to recover"),
        Column::left("translog_ops_recovered", "tor", "translog ops recovered"),
        Column::left(
            "translog_ops_percent",
            "top",
            "percent of translog ops recovered",
        ),
    ],
};

pub(super) const SEGMENT_REPLICATION: Table = Table {
    api: "segment_replication",
    columns: &[
        Column::left("shardId", "s", "shard Id"),
        Column::left("target_node", "tnode", "target node name"),
        Column::left("target_host", "thost", "target host"),
        Column::left("checkpoints_behind", "cpb", "checkpoints behind primary"),
        Column::left("bytes_behind", "bb", "bytes behind primary"),
        Column::left(
            "current_lag",
            "clag",
            "ongoing time elapsed waiting for replica to catch up to primary",
        ),
        Column::left(
            "last_completed_lag",
            "lcl",
            "time taken for replica to catch up to latest primary refresh",
        ),
        Column::left(
            "rejected_requests",
            "rr",
            "count of rejected requests for the replication group",
        ),
    ],
};

pub(super) const TIERS: Table = Table {
    api: "tier",
    columns: &[
        Column::left("index", "i,idx", "index name"),
        Column::left("state", "", " the current state of the migration"),
        Column::left("source", "", " source tier"),
        Column::left("target", "", " destination tier"),
    ],
};

pub(super) const TEMPLATES: Table = Table {
    api: "templates",
    columns: &[
        Column::left("name", "n", "template name"),
        Column::left("index_patterns", "t", "template index patterns"),
        Column::left("order", "o,p", "template application order/priority number"),
        Column::left("version", "v", "version"),
        Column::left(
            "composed_of",
            "c",
            "component templates comprising index template",
        ),
    ],
};

pub(super) const PLUGINS: Table = Table {
    api: "plugins",
    columns: &[
        Column::left("name", "n", "node name"),
        Column::left("component", "c", "component"),
        Column::left("version", "v", "component version"),
    ],
};

/// The columns of `_cat/tasks`, then `more`.
macro_rules! tasks {
    ($($more:expr),*) => {
        Table { api: "tasks", columns: &[
            Column::left("id", "", "id of the task with the node").hidden(),
            Column::left("action", "ac", "task action"),
            Column::left("task_id", "ti", "unique task id"),
            Column::left("parent_task_id", "pti", "parent task id"),
            Column::left("type", "ty", "task type"),
            Column::left("start_time", "start", "start time in ms"),
            Column::left("timestamp", "ts,hms,hhmmss", "start time in HH:MM:SS"),
            Column::left("running_time_ns", "time", "running time ns").hidden(),
            Column::left("running_time", "time", "running time"),
            Column::left("node_id", "ni", "unique node id").hidden(),
            Column::left("ip", "i", "ip address"),
            Column::left("port", "po", "bound transport port").hidden(),
            Column::left("node", "n", "node name"),
            Column::left("version", "v", "es version").hidden(),
            Column::left("x_opaque_id", "x", "X-Opaque-ID header").hidden(),
            $($more),*
        ] }
    };
}

pub(super) const TASKS: Table = tasks!();

/// With `detailed`.
pub(super) const TASKS_DETAILED: Table = tasks!(
    Column::left("description", "desc", "task action"),
    Column::left(
        "resource_stats",
        "",
        "resource consumption info of the task"
    )
    .hidden()
);
