//! What is added to a container: a conversation, unless it goes on, and what was said in it.

use axum::http::{Method, StatusCode};
use edgewit_agent_memory::{
    CONTAINER, OWNER, SESSION, UPDATED, Words, access::owns, config::Config, entry::Entry,
    kind::Kind, learn,
};
use edgewit_ml::Refusal;
use serde_json::{Value, json};

use super::{Containers, Opened, now};
use crate::{error::OpenSearchError, internal::Failed, sm_jobs::encode};

impl Containers {
    /// Adds `entry` to `container`: the ids that it has now. The container learns from it after the answer, if it is asked to.
    pub(super) async fn add(
        &self,
        container: Opened,
        mut entry: Entry,
    ) -> Result<Value, OpenSearchError> {
        let config = entry.configure(container.config);
        if entry.infer && config.llm.is_none() {
            return Err(Refusal::bad(
                "infer=true requires llm_model_id to be configured in memory storage",
            )
            .into());
        }
        let id = &container.id;
        if entry.begins_session(&config) {
            let session = self.begin(&config, id, &entry).await?;
            entry.namespace.insert(SESSION.to_owned(), session);
        } else {
            self.go_on(&config, id, &entry).await?;
        }
        let index = config.index(Kind::Working).unwrap_or_default();
        let document = entry.document(id, self.owner(), now());
        let kept = self.put(&config, &index, &document).await?;
        let mut answer = json!({"working_memory_id": kept});
        if let Some(session) = entry.session() {
            answer[SESSION] = session.into();
        }
        if entry.infer {
            let (containers, id) = (self.clone(), id.clone());
            tokio::spawn(async move { containers.learn(&config, &id, &entry).await });
        }
        Ok(answer)
    }

    /// Keeps a new `document`: its id.
    async fn put(&self, config: &Config, index: &str, document: &Value) -> Result<String, Failed> {
        let path = format!("/{index}/_doc?refresh=true");
        let kept = self.ask(config.system, (Method::POST, &path), Some(document));
        Ok(kept.await?["_id"].as_str().unwrap_or_default().to_owned())
    }

    /// What the model `id` answers to `asked`, for the caller.
    pub(super) async fn model(&self, id: &str, asked: &Words) -> Result<Value, Failed> {
        let path = format!("/_plugins/_ml/models/{}/_predict", encode(id));
        let body = learn::body(asked);
        self.ask(false, (Method::POST, &path), Some(&body)).await
    }

    /// Begins a conversation, which a model sums up: its id.
    async fn begin(
        &self,
        config: &Config,
        container: &str,
        entry: &Entry,
    ) -> Result<String, OpenSearchError> {
        let mut summary = String::new();
        if let Some(model) = config.llm.as_ref().filter(|_| !entry.messages.is_empty()) {
            let asked = learn::ask_summary(config, &entry.messages);
            summary = learn::said(config, None, &self.model(model, &asked).await?)?;
        }
        let document = entry.session_document(container, self.owner(), Some(&summary), now());
        let index = config.index(Kind::Sessions).unwrap_or_default();
        Ok(self.put(config, &index, &document).await?)
    }

    /// Notes that the conversation goes on that `entry` names, which can be new.
    async fn go_on(
        &self,
        config: &Config,
        container: &str,
        entry: &Entry,
    ) -> Result<(), OpenSearchError> {
        let session = entry.session().filter(|id| !id.trim().is_empty());
        let (Some(id), Some(index)) = (session, config.index(Kind::Sessions)) else {
            return Ok(());
        };
        let by_node = config.system;
        let (at, owner) = (now(), self.owner());
        let document = entry.session_document(container, owner, None, at);
        let path = format!("/{index}/_create/{}?refresh=true", encode(id));
        let made = self.answer(by_node, (Method::PUT, &path), Some(&document));
        let (status, answer) = made.await?;
        if status != StatusCode::CONFLICT {
            let reason = answer["error"]["reason"].as_str().unwrap_or_default();
            return if status.is_success() {
                Ok(())
            } else {
                Err(Refusal::status(status.as_u16(), reason).into())
            };
        }
        let known = self.document(by_node, &index, id).await?;
        // The index can have conversations with the same id that somebody else began.
        let is_own = known.is_some_and(|known| {
            known[CONTAINER].as_str() == Some(container) && owns(self.user.as_ref(), &known[OWNER])
        });
        if is_own {
            let path = format!("/{index}/_update/{}?retry_on_conflict=3", encode(id));
            let part = json!({"doc": {UPDATED: at}});
            self.ask(by_node, (Method::POST, &path), Some(&part))
                .await?;
        }
        Ok(())
    }
}
