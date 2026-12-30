//! Documents that an index reads from a stream (ADR 0490): what a message says, and how far an index has read.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/pull-based-ingestion/>

mod message;
mod position;
mod resumed;

pub use message::{Fault, Message, read};
pub use position::{Next, Position};
pub use resumed::Resumed;
