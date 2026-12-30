//! The request class OpenSearch runs an action with, which transport-layer events name in
//! `audit_transport_request_type` (`SearchRequest`) and `ignore_requests` may match. Actions not listed here have no
//! request type in Edgewit's events.

/// Action and request class, for the actions a REST request starts.
const TYPES: &[(&str, &str)] = &[
    ("cluster:admin/repository/put", "PutRepositoryRequest"),
    ("cluster:admin/script/delete", "DeleteStoredScriptRequest"),
    ("cluster:admin/script/get", "GetStoredScriptRequest"),
    ("cluster:admin/script/put", "PutStoredScriptRequest"),
    (
        "cluster:admin/settings/update",
        "ClusterUpdateSettingsRequest",
    ),
    ("cluster:admin/snapshot/create", "CreateSnapshotRequest"),
    ("cluster:admin/snapshot/delete", "DeleteSnapshotRequest"),
    ("cluster:admin/snapshot/get", "GetSnapshotsRequest"),
    ("cluster:admin/snapshot/restore", "RestoreSnapshotRequest"),
    ("cluster:monitor/health", "ClusterHealthRequest"),
    ("cluster:monitor/main", "MainRequest"),
    ("cluster:monitor/nodes/info", "NodesInfoRequest"),
    ("cluster:monitor/nodes/stats", "NodesStatsRequest"),
    ("cluster:monitor/state", "ClusterStateRequest"),
    ("indices:admin/aliases", "IndicesAliasesRequest"),
    ("indices:admin/aliases/get", "GetAliasesRequest"),
    ("indices:admin/close", "CloseIndexRequest"),
    ("indices:admin/create", "CreateIndexRequest"),
    ("indices:admin/delete", "DeleteIndexRequest"),
    ("indices:admin/flush", "FlushRequest"),
    ("indices:admin/forcemerge", "ForceMergeRequest"),
    ("indices:admin/get", "GetIndexRequest"),
    ("indices:admin/ingestion/pause", "PauseIngestionRequest"),
    ("indices:admin/ingestion/resume", "ResumeIngestionRequest"),
    ("indices:admin/mapping/put", "PutMappingRequest"),
    (
        "indices:admin/mappings/fields/get",
        "GetFieldMappingsRequest",
    ),
    ("indices:admin/mappings/get", "GetMappingsRequest"),
    ("indices:admin/open", "OpenIndexRequest"),
    ("indices:admin/refresh", "RefreshRequest"),
    ("indices:admin/rollover", "RolloverRequest"),
    ("indices:admin/settings/update", "UpdateSettingsRequest"),
    ("indices:admin/template/put", "PutIndexTemplateRequest"),
    ("indices:data/read/explain", "ExplainRequest"),
    ("indices:data/read/field_caps", "FieldCapabilitiesRequest"),
    ("indices:data/read/get", "GetRequest"),
    ("indices:data/read/mget", "MultiGetRequest"),
    ("indices:data/read/mget[shard]", "MultiGetShardRequest"),
    ("indices:data/read/msearch", "MultiSearchRequest"),
    ("indices:data/read/mtv", "MultiTermVectorsRequest"),
    (
        "indices:data/read/msearch/template",
        "MultiSearchTemplateRequest",
    ),
    ("indices:data/read/rank_eval", "RankEvalRequest"),
    ("indices:data/read/scroll", "SearchScrollRequest"),
    ("indices:data/read/scroll/clear", "ClearScrollRequest"),
    ("indices:data/read/search", "SearchRequest"),
    ("indices:data/read/search/template", "SearchTemplateRequest"),
    (
        "indices:data/read/search/template/render",
        "SearchTemplateRequest",
    ),
    ("indices:data/read/tv", "TermVectorsRequest"),
    ("indices:data/write/bulk", "BulkRequest"),
    ("indices:data/write/bulk[s]", "BulkShardRequest"),
    ("indices:data/write/delete", "DeleteRequest"),
    ("indices:data/write/delete/byquery", "DeleteByQueryRequest"),
    ("indices:data/write/index", "IndexRequest"),
    ("indices:data/write/reindex", "ReindexRequest"),
    ("indices:data/write/update", "UpdateRequest"),
    ("indices:data/write/update/byquery", "UpdateByQueryRequest"),
    (
        "indices:monitor/ingestion/state",
        "GetIngestionStateRequest",
    ),
    ("indices:monitor/settings/get", "GetSettingsRequest"),
    ("indices:monitor/stats", "IndicesStatsRequest"),
];

/// The request class of `action`, if known.
#[must_use]
pub fn of(action: &str) -> Option<&'static str> {
    TYPES
        .binary_search_by(|(listed, _)| (*listed).cmp(action))
        .ok()
        .map(|at| TYPES[at].1)
}
