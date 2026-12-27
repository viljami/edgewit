//! Databases of places by IP address, as OpenSearch's `ip2geo` processor uses them (ADR 0441). A [`Datasource`] says where
//! a [`Manifest`] is, which is read again every few days; that names an archive, whose table [`Table`] reads line by line.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/ip2geo/>

mod archive;
mod datasource;
mod manifest;
mod table;

pub use datasource::{Database, Datasource, Schedule, State, UpdateStats};
pub use manifest::Manifest;
pub use table::{Place, Table};
