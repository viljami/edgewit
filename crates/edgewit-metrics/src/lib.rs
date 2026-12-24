//! Metrics as their clients send them (ADR 0175), and the document that each data point becomes. No server: `edgewit`
//! answers the requests and stores the documents.

pub mod document;
mod limits;
pub mod otlp;
pub mod remote_write;
mod tally;
pub mod wire;

pub use document::Document;
pub use tally::Tally;
