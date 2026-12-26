//! What an agent keeps of a conversation (ADR 0351): the question, each step to its answer, and the answer.

use axum::http::Method;
use serde_json::{Map, Value, json};

use super::{MESSAGES, Memory, missing};
use crate::{error::OpenSearchError, sm_jobs::encode};

impl Memory {
    /// The question of the message `id` in the conversation `within`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub(crate) async fn question(
        &self,
        within: &str,
        id: &str,
    ) -> Result<Option<String>, OpenSearchError> {
        let found = self.message(id).await?;
        if found["memory_id"].as_str() != Some(within) {
            return Err(missing("Message", id));
        }
        Ok(found["input"].as_str().map(str::to_owned))
    }

    /// Changes the fields in `part` of the message `id`.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub(crate) async fn correct(
        &self,
        id: &str,
        part: Map<String, Value>,
    ) -> Result<(), OpenSearchError> {
        self.change(MESSAGES, id, part).await?;
        Ok(())
    }

    /// Removes the message `id` and the steps to it.
    ///
    /// # Errors
    ///
    /// They cannot be removed.
    pub(crate) async fn unsay(&self, id: &str) -> Result<(), OpenSearchError> {
        let path = format!("/{MESSAGES}/_delete_by_query?conflicts=proceed&refresh=true");
        let steps = json!({"query": {"term": {"parent_message_id": id}}});
        self.ask(Method::POST, &path, Some(&steps)).await?;
        let path = format!("/{MESSAGES}/_doc/{}?refresh=true", encode(id));
        self.ask(Method::DELETE, &path, None).await?;
        Ok(())
    }
}
