//! OpenSearch-compatibility tests. Must pass against real OpenSearch and against Edgewit.
//!
//! Snapshots here are recorded from real OpenSearch (`INSTA_UPDATE=always make oracle`), so matching them on
//! Edgewit is the compatibility proof.

#[path = "../common/response.rs"]
mod response;
#[path = "../common/snapshot.rs"]
mod snapshot;

mod health;
mod root;
