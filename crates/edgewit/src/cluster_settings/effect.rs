//! Puts the settings that whole parts of the node keep to in effect, on every node of a cluster.

use edgewit_alerting::limits as alerting;
use edgewit_core::{
    ingest,
    ism::rules::{self as ism_rules, Rules},
    java_regex::JavaRegex,
    search::query_string::size,
    settings::cluster_wide::{self, Defaults},
};

use super::{
    known::{LONG_QUERY_LOGGED, QUERY_DEPTH, QUERY_LENGTH, REPLICAS},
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
};

/// Sets the limits of searches, tables and pipelines and the defaults of indices (ADR 0444), each setting read with
/// `value`.
pub(super) fn of_limits(value: impl Fn(&str) -> String) {
    let is_on = |name: &str| value(name) == "true";
    let refresh = value(DEFAULT_REFRESH);
    cluster_wide::set(Defaults {
        replicas: value(REPLICAS).parse().unwrap_or(1),
        refresh_every: (refresh.trim() != "-1")
            .then(|| params::duration(&refresh))
            .flatten(),
        shortest_refresh: params::duration(&value(SHORTEST_REFRESH)).unwrap_or_default(),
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
    rolled_up::set(is_on);
    notifications::set(&value, |name| words(&value(name)));
    contexts::limits::set(&value);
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
    search_templates::set_most(value(search_templates::MOST).parse().ok());
    for table in cat::limits::TABLES {
        table.set_limit(&value(table.setting()));
    }
}

/// The words of the setting that is kept as `text`.
fn words(text: &str) -> Vec<String> {
    let list = serde_json::from_str(text);
    list.map(|list| listed(&list)).unwrap_or_default()
}
