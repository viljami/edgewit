//! What the processors of pipelines ask models (ADR 0341, ADR 0343): the texts that [`Models`] waits for go to the models, or
//! to the conversations (ADR 0350), and the answers come back to it.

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
    agents::searching,
    limits::Asking,
    memory::Memory,
    predict::{self, Question},
    settings, store,
};
use crate::{error::OpenSearchError, node::Node, security};

/// What a caller needs to have a model called.
const PREDICT: &str = "cluster:admin/opensearch/ml/predict";

/// What a caller needs to have a model shown.
const FACTS: &str = "cluster:admin/opensearch/ml/models/get";

/// What a caller needs to have a conversation read, and to have something added to it.
pub(crate) const READ: &str = "cluster:admin/opensearch/ml/memory/interaction/list";
pub(crate) const ADD: &str = "cluster:admin/opensearch/ml/memory/interaction/create";

/// How many requests of one write or search are under way at once.
const AT_ONCE: usize = 8;

/// Asks what `models` waits for, as `caller` when security is on. What goes wrong is the answer of the texts that it went
/// wrong for.
pub(crate) async fn ask(node: &Node, models: &mut Models, caller: Option<&Subject>) {
    let requests = models.requests();
    let without_model =
        |request: &Request| request.wish == Wish::Place || is_of_memory(&request.wish);
    let registry = if requests.iter().all(without_model) {
        Ok(Registry::default())
    } else {
        store::load(&node.data_dir).map_err(IndexError::from)
    };
    let answers = requests.iter().map(|request| {
        let registry = registry.as_ref();
        async move {
            // Whoever may write through the pipeline may know the places, as in OpenSearch.
            if request.wish == Wish::Place {
                return crate::ip2geo::places::places(node, request).await;
            }
            allowed(caller, needed(&request.wish))?;
            if request.wish == Wish::Facts {
                let model = registry
                    .map_err(IndexError::clone)?
                    .found_model(&request.model);
                let model = model.map_err(OpenSearchError::from)?;
                return Ok(vec![model.show(); request.texts.len()]);
            }
            if is_of_memory(&request.wish) {
                return remembered(node, request, caller).await;
            }
            if request.wish == Wish::Query {
                let registry = registry.map_err(IndexError::clone)?;
                return Box::pin(searching::queries(node, registry, request, caller)).await;
            }
            let call = Asking {
                registry: registry.map_err(IndexError::clone)?,
                model: &request.model,
                user: caller.map(|caller| caller.user.name.as_str()),
            };
            answer(node, call, request).await
        }
    });
    let answers: Vec<_> = answers.collect();
    let answers: Vec<_> = stream::iter(answers).buffered(AT_ONCE).collect().await;
    for (request, answer) in requests.into_iter().zip(answers) {
        models.answer(request, answer);
    }
}

fn is_of_memory(wish: &Wish) -> bool {
    matches!(wish, Wish::History(_) | Wish::Remembered)
}

/// The action that a caller needs for `wish`.
fn needed(wish: &Wish) -> &'static str {
    match wish {
        Wish::History(_) => READ,
        Wish::Remembered => ADD,
        Wish::Query => searching::EXECUTE,
        Wish::Facts => FACTS,
        _ => PREDICT,
    }
}

/// Refuses a `caller` who may not do `action`.
pub(crate) fn allowed(caller: Option<&Subject>, action: &'static str) -> Result<(), IndexError> {
    let refused = caller.filter(|caller| !caller.privileges.allows_cluster(action));
    refused.map_or(Ok(()), |caller| {
        Err(security::forbidden([action], &caller.user).into())
    })
}

/// What a conversation says to `request`, for `caller`.
async fn remembered(
    node: &Node,
    request: &Request,
    caller: Option<&Subject>,
) -> Result<Vec<Value>, IndexError> {
    let memory = Memory::of(node, caller.map(|caller| caller.user.name.as_str()))?;
    let id = &request.model;
    if let Wish::History(count) = request.wish {
        return Ok(vec![memory.recent(id, count).await?]);
    }
    let mut kept = Vec::new();
    for text in &request.texts {
        let message =
            serde_json::from_str(text).map_err(|err| IndexError::parse(err.to_string()))?;
        kept.push(memory.remember(id, message).await?.into());
    }
    Ok(kept)
}

/// The answer to `request`, one for each text.
async fn answer(
    node: &Node,
    call: Asking<'_>,
    request: &Request,
) -> Result<Vec<Value>, IndexError> {
    if request.wish == Wish::Generated && !node.settings.is_on(settings::GENERATED) {
        let reason = format!("{} is not enabled.", settings::GENERATED);
        return Err(IndexError::illegal_argument(reason));
    }
    // `_predict` says so itself, in its own words.
    if !matches!(request.wish, Wish::Answer(_) | Wish::Generated) {
        let model = call.registry.found_model(call.model);
        model.map_err(OpenSearchError::from)?;
    }
    let texts = request.texts.clone();
    let (question, read): (_, fn(&[Output]) -> _) = match &request.wish {
        Wish::Vector => (Question::Vectors(Call::new(texts, Kind::Passage)), vectors),
        Wish::Words | Wish::Tokens => (
            Question::Words(words::Call {
                texts,
                is_by_id: request.wish == Wish::Tokens,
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
        Wish::Answer(function) => return whole(node, call, request, function).await,
        Wish::Generated => return whole(node, call, request, "remote").await,
        Wish::History(_) | Wish::Remembered | Wish::Place | Wish::Query | Wish::Facts => {
            return Ok(Vec::new());
        }
    };
    let outputs = predict::ask(node, call, question).await?;
    read(&outputs)
}

/// The answers of `_predict` to the bodies in `request`, for a model of `function`.
async fn whole(
    node: &Node,
    call: Asking<'_>,
    request: &Request,
    function: &str,
) -> Result<Vec<Value>, IndexError> {
    let answers = request.texts.iter().map(|body| {
        let body = body.as_bytes();
        let question = Question::Body {
            algorithm: function,
            body,
        };
        predict::ask(node, call, question)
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
