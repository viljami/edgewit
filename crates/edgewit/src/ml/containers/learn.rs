//! What a container learns from an addition, after its answer.

use axum::http::Method;
use edgewit_agent_memory::{
    config::Config,
    decide::{self, Known, Source},
    entry::Entry,
    find,
    kind::Kind,
    learn,
    strategy::Strategy,
};
use serde_json::Value;

use super::{Containers, now};
use crate::{error::OpenSearchError, internal::Failed};

impl Containers {
    /// Has every strategy of `container` learn from `entry`. The history says when one cannot.
    pub(super) async fn learn(&self, config: &Config, container: &str, entry: &Entry) {
        for strategy in config.strategies.iter().filter(|strategy| strategy.is_on()) {
            // One that needs to know more, such as whose the facts are, has nothing to learn here.
            let Some(space) = strategy.space(&entry.namespace) else {
                continue;
            };
            let source = Source {
                container,
                owner: self.owner(),
                strategy,
                space: &space,
                entry,
            };
            if let Err(err) = self.follow(config, source).await {
                let failure = source.failure(err.reason(), now());
                if let Err(err) = self.note(config, &failure).await {
                    tracing::warn!("a memory container has learned nothing: {}", err.reason);
                }
            }
        }
    }

    /// Adds the `failure` to the history, if there is one.
    async fn note(&self, config: &Config, failure: &Value) -> Result<(), Failed> {
        let Some(index) = config.index(Kind::History) else {
            return Err(Failed::without_answer(failure["error"].to_string()));
        };
        let path = format!("/{index}/_doc?refresh=true");
        self.ask(config.system, (Method::POST, &path), Some(failure))
            .await?;
        Ok(())
    }

    /// What a model says to `asked` about `strategy`.
    async fn said(
        &self,
        config: &Config,
        strategy: &Strategy,
        asked: &edgewit_agent_memory::Words,
    ) -> Result<String, OpenSearchError> {
        let model = learn::model(config, strategy).unwrap_or_default();
        let answer = self.model(&model, asked).await?;
        Ok(learn::said(config, Some(strategy), &answer)?)
    }

    /// Learns the facts that `source` has.
    async fn follow(&self, config: &Config, source: Source<'_>) -> Result<(), OpenSearchError> {
        let Source {
            strategy, entry, ..
        } = source;
        let asked = learn::ask_facts(strategy, &entry.messages)?;
        let facts = learn::facts(&self.said(config, strategy, &asked).await?)?;
        let Some(index) = config.index(Kind::LongTerm).filter(|_| !facts.is_empty()) else {
            return Ok(());
        };
        let known = self.known(config, &index, source, &facts).await?;
        let changes = if known.is_empty() {
            decide::add(facts)
        } else {
            let asked = decide::ask(&facts, &known);
            decide::read(&self.said(config, strategy, &asked).await?, &known)?
        };
        if changes.is_empty() {
            return Ok(());
        }
        let made = self
            .bulk(config, &index, source.bulk(&changes, now()))
            .await?;
        let history = source.history(&changes, &made, now());
        if let Some(index) = config.index(Kind::History).filter(|_| !history.is_empty()) {
            self.bulk(config, &index, history).await?;
        }
        match decide::failed(&made) {
            Some(reason) => Err(Failed::without_answer(reason).into()),
            None => Ok(()),
        }
    }

    async fn bulk(&self, config: &Config, index: &str, lines: String) -> Result<Value, Failed> {
        let path = format!("/{index}/_bulk?refresh=true");
        self.ask(config.system, (Method::POST, &path), Some(&lines.into()))
            .await
    }

    /// The facts that are known already and are like the new `facts`.
    async fn known(
        &self,
        config: &Config,
        index: &str,
        source: Source<'_>,
        facts: &[String],
    ) -> Result<Vec<Known>, Failed> {
        let path = format!("/{index}/_search");
        let mut known = Vec::new();
        for search in find::like_facts(config, source, facts) {
            let found = self.ask(config.system, (Method::POST, &path), Some(&search));
            decide::join(&mut known, Known::found(found.await?));
        }
        Ok(known)
    }
}
