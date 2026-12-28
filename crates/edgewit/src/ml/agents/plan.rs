//! Runs of agents that plan.

use edgewit_agents::{
    fault::Fault,
    plan::{Plan, Turn},
};
use edgewit_ml::{Refusal, agent::EXECUTOR};
use serde_json::Value;

use super::run::{Asked, Run, time};

/// What the steps are kept as.
const STEP: &str = "PlanExecuteReflect Agent";

impl Run {
    /// Lets the model plan and another agent do the steps until there is an answer.
    pub(super) async fn plan(&self, asked: &mut Asked) -> Result<Vec<Value>, Fault> {
        let Asked {
            agent,
            params,
            talk,
            depth,
            ..
        } = asked;
        let llm = agent.llm()?;
        params.extend(agent.parameters.clone().unwrap_or_default());
        let missing = || Refusal::bad(format!("[{EXECUTOR}] is missing"));
        let executor = params.get(EXECUTOR).cloned().ok_or_else(missing)?;
        let (_, offers) = Self::offers(agent, params)?;
        let said = talk.as_ref().map(|talk| talk.said.as_slice());
        let mut plan = Plan::new(params.clone(), said.unwrap_or_default(), &offers, &time)?;
        let mut usage = self.counted(&llm.model_id);
        let answer = loop {
            if plan.is_over() {
                let summary = match plan.summary() {
                    Some(params) => self.model(&llm.model_id, &params).await.ok(),
                    None => None,
                };
                if let Some(summary) = &summary {
                    usage.add(plan.interface(), summary);
                }
                break plan.gave_up(summary.as_ref());
            }
            let heard = self.model(&llm.model_id, plan.params()).await?;
            usage.add(plan.interface(), &heard);
            let step = match plan.hear(&heard)? {
                Turn::Answer(answer) => break answer,
                Turn::Do(step) => step,
            };
            let request = plan.request(&step);
            let parts = self.within(executor.clone(), request, *depth + 1).await?;
            for part in &parts {
                usage.merge(part);
            }
            let result = plan.learn(&step, &parts)?;
            if let Some(talk) = talk {
                talk.step(STEP, &step, &result).await?;
            }
        };
        let mut ids = Vec::new();
        if let Some(talk) = talk {
            talk.end(Some(&answer), None).await?;
            ids = talk.parts("parent_interaction_id");
        }
        Ok(plan.parts(ids, &answer, &usage))
    }
}
