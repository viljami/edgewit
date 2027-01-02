//! What processors ask of models (ADR 0341). Pipelines run without waiting for anything, and a model is far away, so a
//! processor that needs an answer writes down what it asks, and the document waits: its run is thrown away, whoever runs
//! the pipelines asks the models for all documents that wait ([`Models::requests`]), and then runs those again, which now
//! find the answers. The processors of search pipelines do the same (ADR 0343).

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::error::IndexError;

/// The most numbers that the answers may have together: each takes as much memory as a word, and a document can have many
/// texts.
const MAX_NUMBERS: usize = 4_000_000;

/// What a model is to say about a text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Wish {
    /// Its vector.
    Vector,
    /// The words that stand for it, and how much each says: an object of numbers.
    Words,
    /// [`Wish::Words`] with the numbers of tokens instead of words, for a `sparse_vector` field (ADR 0512).
    Tokens,
    /// How well it answers this question.
    Score(String),
    /// All that it says when a model of this function gets the text as the body of a `_predict`.
    Answer(String),
    /// [`Wish::Answer`] of a model that is called over the network, for an answer out of the hits of a search (ADR 0350).
    Generated,
    /// The last messages, at most so many, of a conversation instead of a model: a list with the oldest first. There is one
    /// text, which is empty.
    History(u32),
    /// What a datasource instead of a model knows of the IP address that the text is: an object, `null` when it knows nothing,
    /// or `false` when its database is too old (ADR 0441).
    Place,
    /// The id of the message that the text is the JSON of, once a conversation instead of a model has it.
    Remembered,
    /// What is known of the model itself: an object with its `name`, its `algorithm` and its `model_config`. There is one text,
    /// which is empty (ADR 0510).
    Facts,
    /// The query that an agent instead of a model writes for the question that the text is the JSON of (ADR 0506).
    Query,
}

/// Texts that the model `model`, or the conversation or the datasource with that name, is asked about in one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub model: String,
    pub wish: Wish,
    pub texts: Vec<String>,
}

impl Request {
    fn asks(&self) -> Asks {
        (self.model.clone(), self.wish.clone())
    }
}

/// A model, and what it is asked.
type Asks = (String, Wish);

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
    /// By model and wish, and then by text.
    known: HashMap<Asks, HashMap<String, Result<Value, IndexError>>>,
    /// How many numbers the answers have.
    numbers: usize,
    asked: Vec<Asked>,
    does_wait: bool,
}

impl Models {
    /// What `model` says about each of `texts`, by `wish`; `None` when it was not asked yet, which it then will be, together
    /// with what up to `batch` documents ask.
    ///
    /// # Errors
    ///
    /// The model cannot be asked, or refuses one of them.
    pub fn answers(
        &mut self,
        model: &str,
        wish: Wish,
        texts: &[&str],
        batch: usize,
    ) -> Result<Option<Vec<Value>>, IndexError> {
        let asks = (model.to_owned(), wish);
        let known = self.known.get(&asks);
        let mut answers = Vec::with_capacity(texts.len());
        let mut missing = Vec::new();
        for text in texts {
            match known.and_then(|known| known.get(*text)) {
                Some(answer) => answers.push(answer.clone()?),
                None => missing.push((*text).to_owned()),
            }
        }
        if missing.is_empty() {
            return Ok(Some(answers));
        }
        let (model, wish) = asks;
        self.does_wait = true;
        self.asked.push(Asked {
            request: Request {
                model,
                wish,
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
        let mut seen: HashSet<(Asks, String)> = HashSet::new();
        let mut requests: Vec<Request> = Vec::new();
        // Where the documents of a model with this size of a batch go, and how many are there.
        let mut open: HashMap<(Asks, usize), (usize, usize)> = HashMap::new();
        for Asked { mut request, batch } in std::mem::take(&mut self.asked) {
            let asks = request.asks();
            request
                .texts
                .retain(|text| seen.insert((asks.clone(), text.clone())));
            if request.texts.is_empty() {
                continue;
            }
            match open.get_mut(&(asks.clone(), batch)) {
                Some((at, documents)) if *documents < batch => {
                    requests[*at].texts.append(&mut request.texts);
                    *documents += 1;
                }
                _ => {
                    open.insert((asks, batch), (requests.len(), 1));
                    requests.push(request);
                }
            }
        }
        requests
    }

    /// Keeps `answer`, what the model says to each text of `request`.
    pub fn answer(&mut self, request: Request, answer: Result<Vec<Value>, IndexError>) {
        let count = request.texts.len();
        let answer = answer.and_then(|vectors| {
            let numbers = vectors.iter().map(|answer| match answer {
                Value::Array(numbers) => numbers.len(),
                Value::Object(words) => words.len(),
                _ => 0,
            });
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
                "the model [{}] gave {} answers for {count} texts",
                request.model,
                vectors.len()
            )))
        });
        let known = self.known.entry(request.asks()).or_default();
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
