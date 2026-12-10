//! Explicit `mappings` in `PUT /{index}` where Edgewit is narrower than OpenSearch (spec §4).
//!
//! Edgewit-only: OpenSearch accepts `dynamic` on an object field; Edgewit's mapping model has `dynamic` at the root
//! only (ADR 0005), so on a field it is an unknown parameter like any other.

use crate::rejection::refused_create_root_cause;

#[tokio::test]
async fn create_rejects_dynamic_on_object_field() {
    let body = r#"{"mappings":{"properties":{"o":{"dynamic":"false","properties":{"x":{"type":"long"}}}}}}"#;

    let root_cause = refused_create_root_cause("object-dynamic", body).await;

    assert_eq!(root_cause.error_type, "mapper_parsing_exception");
    assert_eq!(
        root_cause.reason,
        "unknown parameter [dynamic] on mapper [o] of type [object]"
    );
}
