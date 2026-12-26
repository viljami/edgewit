//! Asks models for the processors of ingest pipelines (ADR 0341), from the blocking thread that the pipelines run on.

use std::{fmt, sync::Arc};

use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    ingest::{
        models::{Models, Request},
        processor::Target,
    },
};
use edgewit_ml::{
    embedding::{Call, Kind},
    registry::Registry,
    tensor::Output,
};
use edgewit_security::Subject;
use futures_util::{StreamExt as _, stream};
use serde_json::{Map, Value};
use tokio::runtime::Handle;

use crate::{
    error::OpenSearchError,
    ml::{self, predict::Question},
    node::Node,
    security,
};

/// What a caller needs to have a model called.
const PREDICT: &str = "cluster:admin/opensearch/ml/predict";

/// How many requests of one write are under way at once.
const AT_ONCE: usize = 8;

/// The models that a node knows.
#[derive(Clone)]
pub(crate) struct Asker(pub Arc<Node>);

impl fmt::Debug for Asker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Asker")
    }
}

impl Asker {
    /// Asks what `models` waits for, as `caller` when security is on. What goes wrong is the answer of the texts that it
    /// went wrong for.
    pub(super) fn ask(&self, models: &mut Models, caller: Option<&Subject>) {
        let requests = models.requests();
        let refused = caller
            .filter(|caller| !caller.privileges.allows_cluster(PREDICT))
            .map(|caller| security::forbidden([PREDICT], &caller.user));
        let answers = match (refused, Handle::try_current()) {
            (Some(refused), _) => Err(refused.into()),
            (None, Err(none)) => Err(IndexError::of(
                ErrorKind::IllegalStateException,
                none.to_string(),
            )),
            (None, Ok(handle)) => ml::store::load(&self.0.data_dir)
                .map_err(IndexError::from)
                .map(|registry| handle.block_on(self.answers(&registry, &requests))),
        };
        match answers {
            Ok(answers) => {
                for (request, answer) in requests.into_iter().zip(answers) {
                    models.answer(request, answer);
                }
            }
            Err(failed) => {
                for request in requests {
                    models.answer(request, Err(failed.clone()));
                }
            }
        }
    }

    /// The answer to each of `requests`.
    async fn answers(
        &self,
        registry: &Registry,
        requests: &[Request],
    ) -> Vec<Result<Vec<Value>, IndexError>> {
        let asked = requests.iter().map(|request| async move {
            let call = Call::new(request.texts.clone(), Kind::Passage);
            let found = registry.found_model(&request.model);
            found.map_err(OpenSearchError::from)?;
            let outputs =
                ml::predict::ask(&self.0, registry, &request.model, Question::Vectors(call)).await;
            vectors(&outputs?)
        });
        stream::iter(asked).buffered(AT_ONCE).collect().await
    }
}

/// The vectors in `outputs`, one for each text.
fn vectors(outputs: &[Output]) -> Result<Vec<Value>, IndexError> {
    let tensors = outputs.iter().flat_map(|output| &output.tensors);
    let numbers = tensors.map(|tensor| tensor.data.as_deref().map(floats));
    numbers.collect::<Option<_>>().ok_or_else(|| {
        IndexError::of(
            ErrorKind::IllegalStateException,
            "the model's answer has no vectors: its connector needs a post_process_function that finds them",
        )
    })
}

/// `numbers` as OpenSearch keeps those of vectors, `2.0` for `2`.
fn floats(numbers: &[Value]) -> Value {
    let float = |number: &Value| number.as_f64().map_or_else(|| number.clone(), Value::from);
    numbers.iter().map(float).collect()
}

/// The indices of this node, for processors.
pub(super) struct Indices<'a>(pub &'a Engine);

impl Target for Indices<'_> {
    /// `None` too for a document that another node has: its texts are embedded again.
    fn stored(&self, index: &str, id: &str, routing: Option<&str>) -> Option<Map<String, Value>> {
        let (_, shard) = self.0.read_index_routed(index, id, routing).ok()?;
        let stored = shard.get(id).ok()??;
        serde_json::from_str(&stored.source).ok()
    }

    fn max_tokens(&self, index: &str) -> usize {
        super::apply::settings_for(self.0, index)
            .unwrap_or_default()
            .max_tokens()
    }
}

#[cfg(test)]
mod tests;
