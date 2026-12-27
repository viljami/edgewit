//! Models whose archive comes in chunks (ADR 0374): first what the model is, then each chunk. The node keeps the chunks;
//! here is what a model says about them.

use serde_json::{Value, json};

use super::{At, Registry};
use crate::{
    Refusal,
    local::{CHUNK, Content},
    model::{Registration, Source, State},
};

fn failed(reason: &str) -> Refusal {
    Refusal {
        kind: "exception",
        ..Refusal::status(500, reason)
    }
}

impl Registry {
    /// Keeps the model `wanted`, whose chunks are still to come.
    ///
    /// # Errors
    ///
    /// Its id is taken, or its group is not there.
    pub fn announce(&mut self, wanted: Registration, at: At) -> Result<Value, Refusal> {
        let id = self.add(wanted, false, at)?;
        if let Some(mut model) = self.models.get(&id).cloned() {
            model.model_state = State::Registering;
            self.models.put(&id, model);
        }
        Ok(json!({"model_id": id, "status": "CREATED"}))
    }

    /// The content of the model `id`, whose archive comes in chunks.
    fn announced(&self, id: &str) -> Result<&Content, Refusal> {
        let missing = || Refusal {
            kind: "m_l_resource_not_found_exception",
            ..Refusal::status(500, "Failed to find model")
        };
        match &self.models.get(id).ok_or_else(missing)?.source {
            Source::Content(content) if content.total_chunks.is_some() => Ok(content),
            _ => Err(Refusal::bad(
                "The content of this model does not come in chunks",
            )),
        }
    }

    /// Checks chunk `number` of the model `id`, which has `size` bytes, and says whether it is the last one.
    ///
    /// # Errors
    ///
    /// The model is not there or has no such chunk, or the chunk is empty or too large.
    pub fn check_chunk(&self, id: &str, number: u32, size: usize) -> Result<bool, Refusal> {
        let total = self.announced(id)?.total_chunks.unwrap_or_default();
        if number >= total {
            return Err(failed("Chunk number exceeds total chunks"));
        }
        if size == 0 {
            return Err(failed("Chunk size either 0 or null"));
        }
        if size as u64 > CHUNK {
            return Err(failed("Chunk size exceeds 10MB"));
        }
        Ok(number + 1 == total)
    }

    /// Notes that the last chunk of the model `id` is there.
    ///
    /// # Errors
    ///
    /// The model was removed in the meantime.
    pub fn uploaded(&mut self, id: &str, at: At) -> Result<(), Refusal> {
        self.announced(id)?;
        let mut model = self.model(id)?.clone();
        if model.model_state == State::Registering {
            model.model_state = State::Registered;
            model.last_updated_time = at.now;
            self.models.put(id, model);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
