//! What the processors of pipelines ask models (ADR 0341, ADR 0343): the texts that [`Models`] waits for go to the models,
//! and the answers come back to it.

use edgewit_core::{
    error::{ErrorKind, IndexError},
    ingest::models::{Models, Request, Wish},
};
use edgewit_ml::{
    embedding::{Call, Kind},
    registry::Registry,
    similarity,
    tensor::{self, Output},
    words,
};
use edgewit_security::Subject;
use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use serde_json::Value;

use super::{
    predict::{self, Question},
    store,
};
use crate::{error::OpenSearchError, node::Node, security};

/// What a caller needs to have a model called.
const PREDICT: &str = "cluster:admin/opensearch/ml/predict";

/// How many requests of one write or search are under way at once.
const AT_ONCE: usize = 8;

/// Asks what `models` waits for, as `caller` when security is on. What goes wrong is the answer of the texts that it went
/// wrong for.
pub(crate) async fn ask(node: &Node, models: &mut Models, caller: Option<&Subject>) {
    let requests = models.requests();
    let refused = caller
        .filter(|caller| !caller.privileges.allows_cluster(PREDICT))
        .map(|caller| security::forbidden([PREDICT], &caller.user));
    let registry = match refused {
        Some(refused) => Err(refused.into()),
        None => store::load(&node.data_dir).map_err(IndexError::from),
    };
    match registry {
        Ok(registry) => {
            let answers = requests
                .iter()
                .map(|request| answer(node, &registry, request));
            let answers: Vec<_> = answers.collect();
            let answers: Vec<_> = stream::iter(answers).buffered(AT_ONCE).collect().await;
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

/// The answer to `request`, one for each text.
async fn answer(
    node: &Node,
    registry: &Registry,
    request: &Request,
) -> Result<Vec<Value>, IndexError> {
    // `_predict` says so itself, in its own words.
    if !matches!(request.wish, Wish::Answer(_)) {
        let model = registry.found_model(&request.model);
        model.map_err(OpenSearchError::from)?;
    }
    let texts = request.texts.clone();
    let (question, read): (_, fn(&[Output]) -> _) = match &request.wish {
        Wish::Vector => (Question::Vectors(Call::new(texts, Kind::Passage)), vectors),
        Wish::Words => (
            Question::Words(words::Call {
                texts,
                is_by_id: false,
            }),
            found,
        ),
        Wish::Score(query) => (
            Question::Scores(similarity::Call {
                query: query.clone(),
                texts,
            }),
            scores,
        ),
        Wish::Answer(function) => return whole(node, registry, request, function).await,
    };
    let outputs = predict::ask(node, registry, &request.model, question).await?;
    read(&outputs)
}

/// The answers of `_predict` to the bodies in `request`, for a model of `function`.
async fn whole(
    node: &Node,
    registry: &Registry,
    request: &Request,
    function: &str,
) -> Result<Vec<Value>, IndexError> {
    let answers = request.texts.iter().map(|body| {
        let body = body.as_bytes();
        let question = Question::Body {
            algorithm: function,
            body,
        };
        predict::ask(node, registry, &request.model, question)
    });
    let answers: Vec<_> = answers.collect();
    let answers = stream::iter(answers).buffered(AT_ONCE);
    let answers = answers.map_ok(|outputs| tensor::answer(&outputs));
    Ok(answers.try_collect().await?)
}

/// The words in `outputs`, an object for each text.
fn found(outputs: &[Output]) -> Result<Vec<Value>, IndexError> {
    let mut found = Vec::new();
    for output in outputs {
        let answer = output.tensors.first();
        let words = words::of(answer.and_then(|answer| answer.data_as_map.as_ref()));
        found.extend(
            words
                .map_err(OpenSearchError::from)?
                .into_iter()
                .map(Value::Object),
        );
    }
    Ok(found)
}

/// The numbers in `outputs`, a list for each text.
fn numbers<'a>(outputs: &'a [Output], what: &str) -> Result<Vec<&'a [Value]>, IndexError> {
    let tensors = outputs.iter().flat_map(|output| &output.tensors);
    let numbers = tensors.map(|tensor| tensor.data.as_deref());
    numbers.collect::<Option<_>>().ok_or_else(|| {
        IndexError::of(
            ErrorKind::IllegalStateException,
            format!(
                "the model's answer has no {what}: its connector needs a post_process_function that finds them"
            ),
        )
    })
}

/// The vectors in `outputs`, one for each text.
fn vectors(outputs: &[Output]) -> Result<Vec<Value>, IndexError> {
    let vectors = numbers(outputs, "vectors")?.into_iter();
    Ok(vectors.map(floats).collect())
}

/// The scores in `outputs`: the first number for each text.
fn scores(outputs: &[Output]) -> Result<Vec<Value>, IndexError> {
    let scores = numbers(outputs, "scores")?.into_iter();
    Ok(scores
        .map(|numbers| numbers.first().cloned().unwrap_or_default())
        .collect())
}

/// `numbers` as OpenSearch keeps those of vectors, `2.0` for `2`.
fn floats(numbers: &[Value]) -> Value {
    let float = |number: &Value| number.as_f64().map_or_else(|| number.clone(), Value::from);
    numbers.iter().map(float).collect()
}

#[cfg(test)]
mod tests;
