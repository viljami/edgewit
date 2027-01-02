//! Puts the settings that whole parts of the node keep to in effect, on every node of a cluster.

use std::time::Duration;

use edgewit_alerting::limits as alerting;
use edgewit_cluster::state::awareness::{Awareness, PREFIX};
use edgewit_core::{
    ingest,
    ism::{
        history,
        rules::{self as ism_rules, Rules},
    },
    java_regex::JavaRegex,
    search::{query_string::size, repeated},
    settings::cluster_wide::{self, Defaults},
};

use super::{
    known::{HITS_KEPT, LONG_QUERY_LOGGED, QUERY_DEPTH, QUERY_LENGTH, REPLICAS, REQUESTS_KEPT},
    order::{DEFAULT_REFRESH, SHORTEST_REFRESH},
};
use crate::{
    cat, contexts,
    insights::slow,
    limits::breakers,
    logging::requests,
    ml::settings::listed,
    notifications::limits as notifications,
    opaque_id, params, ql,
    search::{rolled_up, shard_count, whole},
    search_templates,
    security::switches,
    tasks::stopped,
};

/// Whether each value of a forced awareness attribute must get as many copies of a shard (ADR 0458).
pub(super) const EVEN_COPIES: &str = "cluster.routing.allocation.awareness.balance";
/// How long the replicas of a node that left wait for it, unless their index says it.
pub(super) const DELAYED: &str = "cluster.routing.allocation.unassigned.node_left.delayed_timeout";

/// Sets the limits of searches, tables and pipelines and the defaults of indices (ADR 0444), each setting read with
/// `value`.
pub(super) fn of_limits(value: impl Fn(&str) -> String) {
    let is_on = |name: &str| value(name) == "true";
    stopped::set(
        is_on(stopped::ENABLED),
        value(stopped::DURATION).parse().ok(),
    );
    let refresh = value(DEFAULT_REFRESH);
    cluster_wide::set(Defaults {
        replicas: value(REPLICAS).parse().unwrap_or(1),
        refresh_every: (refresh.trim() != "-1")
            .then(|| params::duration(&refresh))
            .flatten(),
        shortest_refresh: params::duration(&value(SHORTEST_REFRESH)).unwrap_or_default(),
        attributes: if is_on(EVEN_COPIES) {
            forced_values(&value)
        } else {
            1
        },
        delayed: params::duration(&value(DELAYED)).unwrap_or(Duration::from_secs(60)),
    });
    size::set(size::Limits {
        length: value(QUERY_LENGTH).parse().unwrap_or(size::DEFAULT.length),
        logs_only: is_on(LONG_QUERY_LOGGED),
        depth: value(QUERY_DEPTH).parse().unwrap_or(size::DEFAULT.depth),
    });
    alerting::set(&value);
    ism_rules::set(Rules {
        actions: Some(words(&value(ism_rules::ACTIONS))),
        repositories: words(&value(ism_rules::REPOSITORIES)),
        restricted: JavaRegex::whole(&value(ism_rules::RESTRICTED)).ok(),
    });
    history::set(history::Rules::of(&value));
    rolled_up::set(is_on);
    notifications::set(&value, |name| words(&value(name)));
    contexts::limits::set(&value);
    switches::set(is_on);
    shard_count::set(value(shard_count::SETTING).parse().ok());
    slow::set(&value);
    whole::set_partial(is_on(whole::PARTIAL));
    ingest::limit::set(value(ingest::limit::SETTING).parse().ok());
    ql::limits::set(&value);
    opaque_id::set_longest(value(opaque_id::LENGTH).parse().ok());
    requests::set(
        words(&value(requests::INCLUDE)),
        words(&value(requests::EXCLUDE)),
    );
    breakers::set(&value);
    repeated::set(is_on(REQUESTS_KEPT), value(HITS_KEPT).parse().unwrap_or(0));
    search_templates::set_most(value(search_templates::MOST).parse().ok());
    for table in cat::limits::TABLES {
        table.set_limit(&value(table.setting()));
    }
}

/// The most values a forced awareness attribute has.
fn forced_values(value: impl Fn(&str) -> String) -> u32 {
    let name = format!("{PREFIX}attributes");
    let attributes = value(&name);
    let attributes = Awareness::from_settings([(name.as_str(), attributes.as_str())]).attributes;
    let counts = attributes.iter().map(|attribute| {
        let name = format!("{PREFIX}force.{attribute}.values");
        let values = value(&name);
        let forced = Awareness::from_settings([(name.as_str(), values.as_str())]).force;
        forced.values().map(Vec::len).max().unwrap_or(1)
    });
    u32::try_from(counts.max().unwrap_or(1)).unwrap_or(u32::MAX)
}

/// The words of the setting that is kept as `text`.
fn words(text: &str) -> Vec<String> {
    let list = serde_json::from_str(text);
    list.map(|list| listed(&list)).unwrap_or_default()
}
