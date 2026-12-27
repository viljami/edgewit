//! The memory of agents (ADR 0353), as the memory containers of OpenSearch's ML Commons plugin keep it. A container
//! ([`container`], [`config`]) has up to four indices ([`kind`], [`index`]): conversations, what was said in them, facts that
//! a language model found there, and what changed about the facts. What is added is an [`entry`]. A [`strategy`] says which
//! facts to look for, [`learn`] asks the model for them and [`decide`] turns its answers into changes. [`find`] writes the
//! searches and [`change`] what a request may change. [`retention`] has the rules about how long memories stay (ADR 0370),
//! [`expiry`] what they mean for them and [`report`] what a run removes. Nothing here calls anything.

pub mod access;
pub mod change;
pub mod config;
pub mod container;
pub mod decide;
pub mod entry;
pub mod expiry;
pub mod find;
pub mod index;
pub mod kind;
pub mod learn;
mod read;
pub mod report;
pub mod retention;
pub mod strategy;

use std::collections::BTreeMap;

/// A namespace, tags or metadata: texts by their names.
pub type Words = BTreeMap<String, String>;

/// The fields of the documents that several parts need.
pub const CONTAINER: &str = "memory_container_id";
pub const OWNER: &str = "owner_id";
pub const NAMESPACE: &str = "namespace";
pub const SESSION: &str = "session_id";
pub const TAGS: &str = "tags";
pub const MEMORY: &str = "memory";
pub const EMBEDDING: &str = "memory_embedding";
pub const CREATED: &str = "created_time";
pub const UPDATED: &str = "last_updated_time";
