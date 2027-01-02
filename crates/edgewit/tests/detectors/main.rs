//! `_plugins/_anomaly_detection` (ADR 0346): what the detectors find and write. The answers of the API are compared with
//! those of OpenSearch in the compatibility tests. And `_plugins/_forecast` (ADR 0511), whose answers were compared with
//! those that OpenSearch gave.

mod app;
mod forecasters;
mod old_documents;
mod watching;
