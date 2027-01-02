//! Agents as OpenSearch's ML Commons plugin runs them (ADR 0351), without calling anything: which tools there are
//! ([`catalog`]) and what they are called with ([`call`]), what they search for ([`search`]) and bring ([`output`], [`texts`],
//! [`notes`]), what a model is asked
//! ([`prompt`], [`interface`], [`planner`], [`searching`]) and what it answers ([`reply`]), the turns of a model and its tools ([`chat`]), the tokens
//! that they took ([`usage`]), and what an agent says when it fails ([`fault`]).
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/agents-tools/index/>

use std::collections::BTreeMap;

pub mod call;
pub mod catalog;
pub mod chat;
pub mod fault;
pub mod interface;
pub mod mcp;
pub mod notes;
pub mod output;
pub mod plan;
pub mod planner;
pub mod prompt;
pub mod reply;
pub mod search;
pub mod searching;
pub mod texts;
pub mod usage;

/// What an agent, a tool or a model is given: names and texts.
pub type Params = BTreeMap<String, String>;

/// Whether `params` says that `name` is so.
#[must_use]
pub fn is_on(params: &Params, name: &str) -> bool {
    params
        .get(name)
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"))
}
