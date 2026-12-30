//! What the condition of an alerting trigger gets as `ctx`, and what comes of it.
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/triggers/>

use edgewit_painless::{
    classes::watched::{ACTION, ALERT, ALERT_CONTEXT, CTX, MONITOR, TRIGGER},
    time::{Seconds, Time},
    value::{ListKind, MapKind, Object, Value},
};

use super::{Definition, For, json::value_of};
use crate::error::IndexError;

/// A monitor and one of its triggers, with what a run found.
#[derive(Debug, Clone, Copy)]
pub struct Watched<'a> {
    pub monitor: Monitor<'a>,
    pub trigger: Trigger<'a>,
    pub results: &'a [serde_json::Value],
    /// The time that the monitor looked at, in milliseconds since 1970.
    pub period: (i64, i64),
    /// The alert that is open.
    pub alert: Option<Alert<'a>>,
    /// Why there are no results.
    pub error: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct Monitor<'a> {
    pub id: &'a str,
    pub version: u64,
    pub name: &'a str,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Trigger<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub severity: &'a str,
    /// How many actions it has.
    pub actions: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Alert<'a> {
    pub id: &'a str,
    pub acknowledged: bool,
}

impl Watched<'_> {
    /// Whether `condition` holds.
    ///
    /// # Errors
    ///
    /// 400 for a script that cannot be read, for what it throws, and for a limit that it reaches.
    pub fn meets(&self, condition: &Definition) -> Result<bool, IndexError> {
        let ready = condition.ready(For::Trigger)?;
        let value = condition.run(&ready, self.ctx())?;
        Ok(matches!(value, Value::Bool(true)))
    }

    fn ctx(&self) -> Value {
        let Self {
            monitor,
            trigger,
            alert,
            ..
        } = self;
        let action = |_| facts(ACTION, Vec::new());
        let results = self.results.iter();
        let results = results.map(|result| value_of(result, MapKind::Hash));
        let about = facts(
            MONITOR,
            vec![
                Value::text(monitor.id),
                whole(monitor.version),
                Value::text(monitor.name),
                Value::Bool(monitor.enabled),
            ],
        );
        let of = facts(
            TRIGGER,
            vec![
                Value::text(trigger.id),
                Value::text(trigger.name),
                Value::text(trigger.severity),
                fixed((0..trigger.actions).map(action)),
            ],
        );
        let open = alert.as_ref().map_or(Value::Null, |alert| {
            let alert = vec![
                Value::text(alert.id),
                // The version of a new alert: a run does not know that of another.
                Value::Long(-1),
                Value::Bool(alert.acknowledged),
            ];
            facts(ALERT_CONTEXT, vec![facts(ALERT, alert)])
        });
        let error = self.error.map_or(Value::Null, |why| {
            Value::object(Object::Exception("Exception", Some(why.to_owned()), 0))
        });
        let (start, end) = self.period;
        facts(
            CTX,
            vec![
                about,
                of,
                fixed(results),
                instant(start),
                instant(end),
                open,
                error,
            ],
        )
    }
}

fn facts(class: &'static str, facts: Vec<Value>) -> Value {
    Value::object(Object::Facts(class, facts))
}

fn fixed(items: impl Iterator<Item = Value>) -> Value {
    let items: Vec<Value> = items.collect();
    Value::object(Object::List(ListKind::Fixed, items.into()))
}

fn whole(number: u64) -> Value {
    Value::Long(i64::try_from(number).unwrap_or(i64::MAX))
}

fn instant(millis: i64) -> Value {
    Value::object(Object::Time(Time::Instant(Seconds::of_millis(millis))))
}

#[cfg(test)]
mod tests;
