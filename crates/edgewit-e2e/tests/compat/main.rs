//! OpenSearch-compatibility tests. Must pass against real OpenSearch and against Edgewit.
//!
//! Snapshots here are recorded from real OpenSearch (`INSTA_UPDATE=always make oracle`), so matching them on
//! Edgewit is the compatibility proof.

#[path = "../common/index.rs"]
mod index;
#[path = "../common/rejection.rs"]
mod rejection;
#[path = "../common/response.rs"]
mod response;

mod cat;
mod create_body;
mod delete;
mod encoded_names;
mod health;
mod index_names;
mod indices;
mod mapping_api;
mod mappings;
mod params;
mod root;
