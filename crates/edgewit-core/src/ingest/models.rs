//! What processors ask of models (ADR 0341). Pipelines run without waiting for anything, and a model is far away, so a
//! processor that needs an answer writes down what it asks, and the document waits: its run is thrown away, whoever runs
//! the pipelines asks the models for all documents that wait ([`Models::requests`]), and then runs those again, which now
//! find the answers.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::error::IndexError;

/// The most numbers that the answers may have together: each takes as much memory as a word, and a document can have many
/// texts.
const MAX_NUMBERS: usize = 4_000_000;

/// Texts that the model `model` is asked to embed in one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub model: String,
    pub texts: Vec<String>,
}

/// What one processor asks for one document.
#[derive(Debug)]
struct Asked {
    request: Request,
    /// How many documents may go into one request.
    batch: usize,
}

/// The answers of the models to the documents of one write, and what they are still to be asked.
#[derive(Debug, Default)]
pub struct Models {
    /// By model and then by text.
    known: HashMap<String, HashMap<String, Result<Value, IndexError>>>,
    /// How many numbers the answers have.
    numbers: usize,
    asked: Vec<Asked>,
    does_wait: bool,
}

impl Models {
    /// What `model` makes of each of `texts`; `None` when it was not asked yet, which it then will be, together with what
    /// up to `batch` documents ask.
    ///
    /// # Errors
    ///
    /// The model cannot be asked, or refuses one of them.
    pub fn vectors(
        &mut self,
        model: &str,
        texts: &[&str],
        batch: usize,
    ) -> Result<Option<Vec<Value>>, IndexError> {
        let known = self.known.get(model);
        let mut vectors = Vec::with_capacity(texts.len());
        let mut missing = Vec::new();
        for text in texts {
            match known.and_then(|known| known.get(*text)) {
                Some(answer) => vectors.push(answer.clone()?),
                None => missing.push((*text).to_owned()),
            }
        }
        if missing.is_empty() {
            return Ok(Some(vectors));
        }
        self.does_wait = true;
        self.asked.push(Asked {
            request: Request {
                model: model.to_owned(),
                texts: missing,
            },
            batch,
        });
        Ok(None)
    }

    /// Whether a processor asked something since the last call of this.
    pub fn take_wait(&mut self) -> bool {
        std::mem::take(&mut self.does_wait)
    }

    /// How many texts are to be asked.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.asked
            .iter()
            .map(|asked| asked.request.texts.len())
            .sum()
    }

    /// The requests that bring what was asked, no text twice.
    pub fn requests(&mut self) -> Vec<Request> {
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut requests: Vec<Request> = Vec::new();
        // Where the documents of a model with this size of a batch go, and how many are there.
        let mut open: HashMap<(String, usize), (usize, usize)> = HashMap::new();
        for Asked { mut request, batch } in std::mem::take(&mut self.asked) {
            let model = request.model.clone();
            request
                .texts
                .retain(|text| seen.insert((model.clone(), text.clone())));
            if request.texts.is_empty() {
                continue;
            }
            match open.get_mut(&(model.clone(), batch)) {
                Some((at, documents)) if *documents < batch => {
                    requests[*at].texts.append(&mut request.texts);
                    *documents += 1;
                }
                _ => {
                    open.insert((model, batch), (requests.len(), 1));
                    requests.push(request);
                }
            }
        }
        requests
    }

    /// Keeps `answer`, a vector for each text of `request`.
    pub fn answer(&mut self, request: Request, answer: Result<Vec<Value>, IndexError>) {
        let count = request.texts.len();
        let answer = answer.and_then(|vectors| {
            let numbers = vectors.iter().filter_map(Value::as_array).map(Vec::len);
            self.numbers += numbers.sum::<usize>();
            if self.numbers > MAX_NUMBERS {
                return Err(IndexError::illegal_argument(format!(
                    "a model gave more than {MAX_NUMBERS} numbers for the texts of one document, which is more than \
                     Edgewit can hold"
                )));
            }
            if vectors.len() == count {
                return Ok(vectors);
            }
            Err(IndexError::illegal_argument(format!(
                "the model [{}] gave {} vectors for {count} texts",
                request.model,
                vectors.len()
            )))
        });
        let known = self.known.entry(request.model).or_default();
        match answer {
            Ok(vectors) => known.extend(request.texts.into_iter().zip(vectors.into_iter().map(Ok))),
            Err(error) => known.extend(
                request
                    .texts
                    .into_iter()
                    .map(|text| (text, Err(error.clone()))),
            ),
        }
    }
}

#[cfg(test)]
mod tests;
