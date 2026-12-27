//! The actions of security analytics (ADR 0423 and 0424).

use crate::action::{Access, UNCLASSIFIED, cluster};

/// The action of `/_plugins/_security_analytics/` and then `rest`.
pub(super) fn action(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (method, rest) {
        ("GET", ["alerts"]) => "cluster:admin/opensearch/securityanalytics/alerts/get",
        ("GET", ["findings", "_search"]) => {
            "cluster:admin/opensearch/securityanalytics/findings/get"
        }
        ("GET", ["findings", "correlate"]) => {
            "cluster:admin/opensearch/securityanalytics/correlations/findings"
        }
        ("GET", ["correlations"]) => "cluster:admin/opensearch/securityanalytics/correlations/list",
        ("POST", ["correlation", "rules", "_search"]) => {
            "cluster:admin/opensearch/securityanalytics/correlation/rule/search"
        }
        ("POST", ["correlation", "rules"]) | ("PUT", ["correlation", "rules", _]) => {
            "cluster:admin/index/correlation/rules/create"
        }
        ("DELETE", ["correlation", "rules", _]) => "cluster:admin/index/correlation/rules/delete",
        ("POST", ["detectors", _, "_acknowledge", "alerts"]) => {
            "cluster:admin/opensearch/securityanalytics/alerts/ack"
        }
        ("POST", ["detectors", "_search"]) => {
            "cluster:admin/opensearch/securityanalytics/detector/search"
        }
        ("GET" | "HEAD", ["detectors", _]) => {
            "cluster:admin/opensearch/securityanalytics/detector/get"
        }
        ("POST", ["detectors"]) | ("PUT", ["detectors", _]) => {
            "cluster:admin/opensearch/securityanalytics/detector/write"
        }
        ("DELETE", ["detectors", _]) => {
            "cluster:admin/opensearch/securityanalytics/detector/delete"
        }
        ("POST", ["rules", "_search"]) => "cluster:admin/opensearch/securityanalytics/rule/search",
        ("GET", ["rules", "categories"]) => {
            "cluster:admin/opensearch/securityanalytics/rules/categories"
        }
        ("POST", ["rules"]) | ("PUT", ["rules", _]) => {
            "cluster:admin/opensearch/securityanalytics/rule/write"
        }
        ("DELETE", ["rules", _]) => "cluster:admin/opensearch/securityanalytics/rule/delete",
        _ => UNCLASSIFIED,
    }])
}
