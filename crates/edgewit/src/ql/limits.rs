//! The cluster settings that SQL and PPL statements are held to (ADR 0446), from their names to what the statements look at.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/settings/>

use edgewit_core::sql::limits::{self, DEFAULT, Limits, Patterns};

use crate::sql;

/// The most rows of an answer.
pub(crate) const ROWS: &str = "plugins.query.size_limit";
/// Whether a field shows all its values, not only the first.
pub(crate) const SHOWS_LISTS: &str = "plugins.query.field_type_tolerance";
/// How long a cursor lives after each page.
pub(crate) const KEEP_ALIVE: &str = "plugins.sql.cursor.keep_alive";
/// The most rows that a join reads of its search: zero and less are all.
pub(crate) const JOIN_ROWS: &str = "plugins.ppl.join.subsearch_maxout";
/// The most values of `values()`: zero and less are all.
pub(crate) const VALUES: &str = "plugins.ppl.values.max.limit";
/// The most matches of `rex`.
pub(crate) const MATCHES: &str = "plugins.ppl.rex.max_match.limit";
/// How many rows of its search an `in [...]` of PPL looks among.
pub(crate) const LISTED_ROWS: &str = "plugins.ppl.subsearch.maxout";
/// Whether PPL has right, full and cross joins.
pub(crate) const ALL_JOINS: &str = "plugins.calcite.all_join_types.allowed";
/// What `patterns` does where a query does not say.
pub(crate) const METHOD: &str = "plugins.ppl.pattern.method";
pub(crate) const MODE: &str = "plugins.ppl.pattern.mode";
pub(crate) const SAMPLES: &str = "plugins.ppl.pattern.max.sample.count";
pub(crate) const BUFFER: &str = "plugins.ppl.pattern.buffer.limit";
pub(crate) const NUMBERED: &str = "plugins.ppl.pattern.show.numbered.token";

/// Puts the settings in effect, each read with `value`.
pub(crate) fn set(value: impl Fn(&str) -> String) {
    limits::set(read(&value));
    sql::set_keep_alive(value(KEEP_ALIVE));
}

fn read(value: impl Fn(&str) -> String) -> Limits {
    let is = |name: &str, word: &str| value(name).eq_ignore_ascii_case(word);
    // Zero and less are no limit.
    let above_zero = |name: &str| value(name).parse::<u64>().ok().filter(|most| *most > 0);
    let count = |name: &str, usual: usize| value(name).parse().unwrap_or(usual);
    Limits {
        rows: value(ROWS).parse().unwrap_or(DEFAULT.rows),
        shows_lists: !is(SHOWS_LISTS, "false"),
        join_rows: above_zero(JOIN_ROWS),
        listed_rows: above_zero(LISTED_ROWS),
        values: above_zero(VALUES).and_then(|most| usize::try_from(most).ok()),
        matches: count(MATCHES, DEFAULT.matches),
        allows_all_joins: is(ALL_JOINS, "true"),
        patterns: Patterns {
            is_brain: is(METHOD, "brain"),
            is_grouped: is(MODE, "aggregation"),
            is_numbered: is(NUMBERED, "true"),
            samples: count(SAMPLES, DEFAULT.patterns.samples),
            at_once: count(BUFFER, DEFAULT.patterns.at_once),
        },
    }
}

#[cfg(test)]
mod tests;
