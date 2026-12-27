//! What the conditions of a transition look at.

use jiff::Timestamp;

use super::{TRANSITION_STEP, millis};
use crate::{
    catalog::IndexMeta,
    engine::Engine,
    error::IndexError,
    ism::{Condition, State, Transition, managed::Managed},
    units,
};

/// An index at `now_ms`.
pub(super) struct Facts {
    now_ms: i64,
    created: i64,
    rolled_over: Option<i64>,
    in_state_since: Option<i64>,
    waits_since: i64,
    aliases: usize,
    docs: u64,
    bytes: u64,
}

/// What a condition finds, as the simulation of a policy shows it.
pub(super) struct Judged {
    pub name: &'static str,
    pub met: bool,
    pub current: String,
    pub required: String,
}

impl Facts {
    /// Those that the transitions of `state` need: only some count documents.
    pub(super) fn of(
        engine: &Engine,
        meta: &IndexMeta,
        managed: &Managed,
        state: &State,
        now_ms: i64,
    ) -> Result<Self, IndexError> {
        let (docs, bytes) = if state.transitions.iter().any(Transition::counts) {
            let held = engine.stats_of(&meta.name)?;
            (held.docs(), held.bytes())
        } else {
            (0, 0)
        };
        // A cron condition counts from when the index began to wait.
        let waits = managed
            .step
            .as_ref()
            .filter(|step| step.name == TRANSITION_STEP);
        Ok(Self {
            now_ms,
            created: i64::try_from(meta.creation_date).unwrap_or(i64::MAX),
            rolled_over: managed.rollover_time,
            in_state_since: managed.state.as_ref().map(|state| state.start_time),
            waits_since: waits.map_or(now_ms, |step| step.start_time),
            aliases: meta.aliases.len(),
            docs,
            bytes,
        })
    }

    /// What `condition` finds; `None` for those that look at the disks and other indices.
    pub(super) fn judge(&self, condition: &Condition) -> Option<Judged> {
        let judged = |name, met, current, required| Judged {
            name,
            met,
            current,
            required,
        };
        Some(match condition {
            Condition::Always => judged("unconditional", true, String::new(), String::new()),
            Condition::MinIndexAge(least) => {
                self.age("min_index_age", Some(self.created), "", least)
            }
            Condition::MinRolloverAge(least) => {
                let never = "index has never been rolled over";
                self.age("min_rollover_age", self.rolled_over, never, least)
            }
            Condition::MinStateAge(least) => {
                let never = "state start time unknown (index not yet managed)";
                self.age("min_state_age", self.in_state_since, never, least)
            }
            Condition::MinDocCount(least) => judged(
                "min_doc_count",
                self.docs >= *least,
                self.docs.to_string(),
                least.to_string(),
            ),
            Condition::MinSize(least) => {
                let least = units::bytes(least).unwrap_or(u64::MAX);
                let shown = units::bytes_text;
                judged(
                    "min_size",
                    self.bytes >= least,
                    shown(self.bytes),
                    shown(least),
                )
            }
            Condition::NoAlias(none) => judged(
                "no_alias",
                *none == (self.aliases == 0),
                match self.aliases {
                    0 => "no aliases".to_owned(),
                    count => format!("{count} alias(es)"),
                },
                if *none {
                    "no aliases (no_alias=true)".to_owned()
                } else {
                    "at least one alias (no_alias=false)".to_owned()
                },
            ),
            Condition::Cron(times) => {
                let next = times.next_after(self.waits_since).unwrap_or_default();
                let shown = |at: i64| {
                    let at = Timestamp::from_millisecond(at);
                    at.map(|at| at.to_string()).unwrap_or_default()
                };
                judged(
                    "cron",
                    next.is_some_and(|next| next <= self.now_ms),
                    shown(self.now_ms),
                    next.map_or_else(
                        || "never fires".to_owned(),
                        |next| format!("next fire at {}", shown(next)),
                    ),
                )
            }
            Condition::MaxTotalSize(_) | Condition::MinFreeDisk(_) => return None,
        })
    }

    /// Whether `least` has gone by `since` then; `never` says that there is no such time.
    fn age(&self, name: &'static str, since: Option<i64>, never: &str, least: &str) -> Judged {
        let age = since.map(|since| self.now_ms.saturating_sub(since));
        let least = millis(least);
        Judged {
            name,
            met: age.is_some_and(|age| age >= least),
            current: age.map_or_else(|| never.to_owned(), units::time_text),
            required: units::time_text(least),
        }
    }
}
