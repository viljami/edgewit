//! Whether the condition of a trigger over the whole result holds.

use edgewit_core::painless::{
    Definition,
    watched::{self, Watched},
};
use serde_json::{Value, json};

use super::Found;
use crate::{
    alert::{Alert, State},
    monitor::Input,
    trigger::Trigger,
};

impl Found<'_> {
    /// Whether `condition` holds for a trigger with its open alert, and in which clusters. One about several is asked about
    /// each alone.
    pub(super) fn holds(
        &self,
        condition: &Definition,
        of: (&Trigger, Option<&Alert>),
    ) -> (Result<bool, String>, Option<Vec<String>>) {
        let results = self.result.as_ref().ok();
        let of_all = || self.meets(condition, of, results.map(std::slice::from_ref));
        let input = self.monitor.input.as_ref();
        let (Some(Input::Api(metrics)), Some(local)) = (input, self.cluster) else {
            return (of_all(), None);
        };
        if !metrics.asks_others(local) {
            let holds = of_all();
            let fired = (holds == Ok(true)).then(|| local.to_owned());
            return (holds, Some(fired.into_iter().collect()));
        }
        let answers = results.and_then(Value::as_object);
        let mut fired = Vec::new();
        for (cluster, answer) in answers.into_iter().flatten() {
            let result = json!({cluster: answer});
            match self.meets(condition, of, Some(std::slice::from_ref(&result))) {
                Ok(true) => fired.push(cluster.clone()),
                Ok(false) => {}
                Err(why) => return (Err(why), Some(Vec::new())),
            }
        }
        (Ok(!fired.is_empty()), Some(fired))
    }

    fn meets(
        &self,
        condition: &Definition,
        (trigger, alert): (&Trigger, Option<&Alert>),
        results: Option<&[Value]>,
    ) -> Result<bool, String> {
        let watched = Watched {
            monitor: watched::Monitor {
                id: self.id,
                version: self.version,
                name: &self.monitor.name,
                enabled: self.monitor.enabled.is_some(),
            },
            trigger: watched::Trigger {
                id: &trigger.id,
                name: &trigger.name,
                severity: &trigger.severity,
                actions: trigger.actions.len(),
            },
            results: results.unwrap_or_default(),
            period: (self.start, self.end),
            alert: alert.map(|alert| watched::Alert {
                id: &alert.id,
                acknowledged: alert.state == State::Acknowledged,
            }),
            error: self.result.as_ref().err().map(String::as_str),
        };
        watched.meets(condition).map_err(self.scripts.tell)
    }
}
