//! The gauge tables of [`super::families`]: each gauge's name, help, where its value is in the JSON answers, and
//! its unit.

/// One gauge read from a JSON section: its name after the prefix and its section's own prefix, its help, the path of
/// its value and the factor that turns the value into the gauge's unit.
pub(super) struct Gauge {
    pub name: &'static str,
    pub help: &'static str,
    pub path: &'static str,
    pub scale: f64,
}

pub(super) const fn plain(name: &'static str, help: &'static str, path: &'static str) -> Gauge {
    Gauge {
        name,
        help,
        path,
        scale: 1.0,
    }
}

/// A gauge in seconds read from milliseconds.
pub(super) const fn millis(name: &'static str, help: &'static str, path: &'static str) -> Gauge {
    Gauge {
        name,
        help,
        path,
        scale: 0.001,
    }
}

/// The index statistics a node's `indices_*` and an index's `index_*` gauges share.
pub(super) const INDEX_STATS: &[Gauge] = &[
    plain("doc_number", "Total number of documents", "docs.count"),
    plain(
        "doc_deleted_number",
        "Number of deleted documents",
        "docs.deleted",
    ),
    plain(
        "store_size_bytes",
        "Store size of the indices in bytes",
        "store.size_in_bytes",
    ),
    plain(
        "indexing_delete_count",
        "Count of documents deleted",
        "indexing.delete_total",
    ),
    plain(
        "indexing_delete_current_number",
        "Number of delete operations currently in progress",
        "indexing.delete_current",
    ),
    millis(
        "indexing_delete_time_seconds",
        "Time spent while deleting documents",
        "indexing.delete_time_in_millis",
    ),
    plain(
        "indexing_index_count",
        "Count of documents indexed",
        "indexing.index_total",
    ),
    plain(
        "indexing_index_current_number",
        "Number of index operations currently in progress",
        "indexing.index_current",
    ),
    plain(
        "indexing_index_failed_count",
        "Count of failed to index documents",
        "indexing.index_failed",
    ),
    millis(
        "indexing_index_time_seconds",
        "Time spent while indexing documents",
        "indexing.index_time_in_millis",
    ),
    plain(
        "indexing_noop_update_count",
        "Count of noop document updates",
        "indexing.noop_update_total",
    ),
    plain(
        "indexing_is_throttled_bool",
        "Is indexing throttling ?",
        "indexing.is_throttled",
    ),
    millis(
        "indexing_throttle_time_seconds",
        "Time spent while throttling",
        "indexing.throttle_time_in_millis",
    ),
    plain(
        "search_open_contexts_number",
        "Number of search open contexts",
        "search.open_contexts",
    ),
    plain(
        "search_fetch_count",
        "Count of search fetches",
        "search.fetch_total",
    ),
    plain(
        "search_fetch_current_number",
        "Number of search fetches currently in progress",
        "search.fetch_current",
    ),
    millis(
        "search_fetch_time_seconds",
        "Time spent while search fetches",
        "search.fetch_time_in_millis",
    ),
    plain(
        "search_query_count",
        "Count of search queries",
        "search.query_total",
    ),
    plain(
        "search_query_current_number",
        "Number of search queries currently in progress",
        "search.query_current",
    ),
    millis(
        "search_query_time_seconds",
        "Time spent while search queries",
        "search.query_time_in_millis",
    ),
    plain(
        "search_scroll_count",
        "Count of search scrolls",
        "search.scroll_total",
    ),
    plain(
        "search_scroll_current_number",
        "Number of open scroll contexts",
        "search.scroll_current",
    ),
    millis(
        "search_scroll_time_seconds",
        "Time spent while search scrolls",
        "search.scroll_time_in_millis",
    ),
    plain("refresh_total_count", "Count of refreshes", "refresh.total"),
    millis(
        "refresh_total_time_seconds",
        "Time spent while refreshes",
        "refresh.total_time_in_millis",
    ),
    plain(
        "refresh_listeners_number",
        "Number of refresh listeners",
        "refresh.listeners",
    ),
    plain(
        "refresh_external_total_count",
        "Count of external refreshes",
        "refresh.external_total",
    ),
    millis(
        "refresh_external_total_time_seconds",
        "Time spent while external refreshes",
        "refresh.external_total_time_in_millis",
    ),
    plain(
        "suggest_current_number",
        "Number of suggests currently in progress",
        "search.suggest_current",
    ),
    plain("suggest_count", "Count of suggests", "search.suggest_total"),
    millis(
        "suggest_time_seconds",
        "Time spent while making suggests",
        "search.suggest_time_in_millis",
    ),
];

/// A node's `process_*`, `os_*` and `fs_total_*` gauges, from its `_nodes/stats` entry.
pub(super) const NODE_STATS: &[Gauge] = &[
    plain(
        "process_cpu_percent",
        "CPU percentage used by ES process",
        "process.cpu.percent",
    ),
    millis(
        "process_cpu_time_seconds",
        "CPU time used by ES process",
        "process.cpu.total_in_millis",
    ),
    plain(
        "process_mem_total_virtual_bytes",
        "Memory used by ES process",
        "process.mem.total_virtual_in_bytes",
    ),
    plain(
        "process_file_descriptors_open_number",
        "Open file descriptors",
        "process.open_file_descriptors",
    ),
    plain(
        "process_file_descriptors_max_number",
        "Max file descriptors",
        "process.max_file_descriptors",
    ),
    plain("os_cpu_percent", "CPU usage in percent", "os.cpu.percent"),
    plain(
        "os_load_average_one_minute",
        "CPU load",
        "os.cpu.load_average.1m",
    ),
    plain(
        "os_load_average_five_minutes",
        "CPU load",
        "os.cpu.load_average.5m",
    ),
    plain(
        "os_load_average_fifteen_minutes",
        "CPU load",
        "os.cpu.load_average.15m",
    ),
    plain("os_mem_free_bytes", "Memory free", "os.mem.free_in_bytes"),
    plain(
        "os_mem_free_percent",
        "Memory free in percent",
        "os.mem.free_percent",
    ),
    plain("os_mem_used_bytes", "Memory used", "os.mem.used_in_bytes"),
    plain(
        "os_mem_used_percent",
        "Memory used in percent",
        "os.mem.used_percent",
    ),
    plain(
        "os_mem_total_bytes",
        "Total memory size",
        "os.mem.total_in_bytes",
    ),
    plain("os_swap_free_bytes", "Swap free", "os.swap.free_in_bytes"),
    plain("os_swap_used_bytes", "Swap used", "os.swap.used_in_bytes"),
    plain(
        "os_swap_total_bytes",
        "Total swap size",
        "os.swap.total_in_bytes",
    ),
    plain(
        "fs_total_total_bytes",
        "Total disk space for all mount points",
        "fs.total.total_in_bytes",
    ),
    plain(
        "fs_total_available_bytes",
        "Available disk space for all mount points",
        "fs.total.available_in_bytes",
    ),
    plain(
        "fs_total_free_bytes",
        "Free disk space for all mountpoints",
        "fs.total.free_in_bytes",
    ),
];

/// A data path's `fs_path_*` gauges, from an entry of `fs.data`.
pub(super) const FS_PATH: &[Gauge] = &[
    plain("fs_path_total_bytes", "Total disk space", "total_in_bytes"),
    plain(
        "fs_path_available_bytes",
        "Available disk space",
        "available_in_bytes",
    ),
    plain("fs_path_free_bytes", "Free disk space", "free_in_bytes"),
];

/// The cluster's gauges, from its health.
pub(super) const CLUSTER: &[Gauge] = &[
    plain(
        "cluster_nodes_number",
        "Number of nodes in the cluster",
        "number_of_nodes",
    ),
    plain(
        "cluster_datanodes_number",
        "Number of data nodes in the cluster",
        "number_of_data_nodes",
    ),
    plain(
        "cluster_shards_active_percent",
        "Percent of active shards",
        "active_shards_percent_as_number",
    ),
    plain(
        "cluster_pending_tasks_number",
        "Number of pending tasks",
        "number_of_pending_tasks",
    ),
    millis(
        "cluster_task_max_waiting_time_seconds",
        "Max waiting time for tasks",
        "task_max_waiting_in_queue_millis",
    ),
    plain(
        "cluster_is_timedout_bool",
        "Is the cluster timed out ?",
        "timed_out",
    ),
    plain(
        "cluster_inflight_fetch_number",
        "Number of in flight fetches",
        "number_of_in_flight_fetch",
    ),
];

/// The `type` label of `cluster_shards_number` and the health field it counts.
pub(super) const CLUSTER_SHARDS: &[(&str, &str)] = &[
    ("active", "active_shards"),
    ("active_primary", "active_primary_shards"),
    ("delayed_unassigned", "delayed_unassigned_shards"),
    ("initializing", "initializing_shards"),
    ("relocating", "relocating_shards"),
    ("unassigned", "unassigned_shards"),
];

/// The `type` label of `index_shards_number` and the index health field it counts.
pub(super) const INDEX_SHARDS: &[(&str, &str)] = &[
    ("active", "active_shards"),
    ("shards", "number_of_shards"),
    ("active_primary", "active_primary_shards"),
    ("initializing", "initializing_shards"),
    ("relocating", "relocating_shards"),
    ("unassigned", "unassigned_shards"),
];

/// The roles `node_role_bool` always names, whether the node has them or not.
pub(super) const ROLES: &[&str] = &["master", "data", "ingest"];
