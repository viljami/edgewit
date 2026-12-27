//! `geojson-feature` (ADR 0299), as OpenSearch 3.10.1 runs it.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/geojson-feature/>

use crate::listed::documents_are_changed;

/// Edgewit's own tests hold its processor against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/ingest/processor/feature/features.json");

#[tokio::test]
async fn features_become_documents_as_listed() {
    documents_are_changed(LIST).await;
}
