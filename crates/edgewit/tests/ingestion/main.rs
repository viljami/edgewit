//! Indices that read their documents from a topic (ADR 0490), beside a broker in the process, or from a stand-in for Kinesis.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/pull-based-ingestion/>

mod failures;
mod kinesis;
mod reading;
mod requests;
mod security;
mod setup;
