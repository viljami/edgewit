//! What neural search counts (ADR 0372), as the plugin of OpenSearch names and shows it. What a processor is comes from
//! its configuration ([`usage`]), a node counts how often each ran ([`counts`]), and [`answer`] puts together what the
//! nodes say. Nothing here knows of requests, searches or nodes.

#![forbid(unsafe_code)]

pub mod answer;
pub mod counts;
pub mod names;
pub mod usage;
