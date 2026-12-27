//! The cluster settings of the objects that Edgewit has: `opensearch.observability.*`.

/// How many objects a list has at most when it does not say it.
pub const LISTED: &str = "opensearch.observability.general.defaultItemsQueryCount";

/// Whether the role `all_access` sees the objects of everybody.
pub const ADMIN: &str = "opensearch.observability.access.adminAccess";
pub const ADMINS: &[&str] = &["Standard", "AllObservabilityObjects"];

/// Who sees an object: everybody, its writer, or who shares a role or a backend role with the writer.
pub const FILTER_BY: &str = "opensearch.observability.access.filterBy";
pub const FILTERS: &[&str] = &["NoFilter", "User", "Roles", "BackendRoles"];

/// The roles that do not count for [`FILTER_BY`].
pub const IGNORED: &str = "opensearch.observability.access.ignoreRoles";
pub const DEFAULT_IGNORED: &str =
    r#"["own_index","opensearch_dashboards_user","notebooks_full_access","notebooks_read_access"]"#;
