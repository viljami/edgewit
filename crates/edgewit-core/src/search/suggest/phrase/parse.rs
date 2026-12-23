//! The options of a `phrase` suggester.

use super::{Generator, Phrase, Smoothing};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    search::suggest::options::{self, Shape, is_value},
};

/// Parses the options of a `phrase` suggester.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for another option and its `illegal_argument_exception` for a value out of range.
pub fn parse(params: &[Field]) -> Result<(Shape, Phrase), IndexError> {
    let mut shape = Shape::default();
    let mut phrase = Phrase {
        separator: " ".to_owned(),
        likelihood: f64::from(0.95_f32),
        confidence: 1.0,
        max_errors: 0.5,
        gram_size: None,
        single_words: true,
        token_limit: 10,
        tags: None,
        smoothing: Smoothing::default(),
        generators: Vec::new(),
    };
    for field in params {
        match (&field.value.kind, field.name.as_str()) {
            (Kind::Array(items), "direct_generator") => {
                for item in items {
                    if item.fields().is_none() {
                        return Err(unsupported(&field.name, item));
                    }
                    phrase.generators.push(Generator::parse(item)?);
                }
            }
            (Kind::Object(params), "smoothing") => phrase.smoothing = smoothing(params)?,
            (Kind::Object(params), "highlight") => phrase.tags = tags(params)?,
            (Kind::Object(params), "collate") => collate(params)?,
            // OpenSearch's words, for objects too.
            (Kind::Array(_) | Kind::Object(_), name) => {
                let reason = format!("suggester[phrase]  doesn't support array field [{name}]");
                return Err(IndexError::parsing(reason, field.value.pos));
            }
            (_, name) => {
                let known = is_value(&field.value) && (shape.read(field)? || phrase.read(field)?);
                if !known {
                    return Err(unsupported(name, &field.value));
                }
            }
        }
    }
    Ok((shape.whole(params)?, phrase))
}

fn unsupported(name: &str, node: &Node) -> IndexError {
    let reason = format!("suggester[phrase] doesn't support field [{name}]");
    IndexError::parsing(reason, node.pos)
}

fn illegal(reason: &str) -> IndexError {
    IndexError::illegal_argument(reason)
}

impl Phrase {
    /// Reads `field` when it is one of the options with one value.
    fn read(&mut self, field: &Field) -> Result<bool, IndexError> {
        match field.name.as_str() {
            "separator" => self.separator = options::text(&field.value),
            "max_errors" => {
                self.max_errors = options::float(field)?;
                if self.max_errors <= 0.0 {
                    return Err(illegal("max_error must be > 0.0"));
                }
            }
            "confidence" => {
                self.confidence = f64::from(options::float(field)?);
                if self.confidence < 0.0 {
                    return Err(illegal("confidence must be >= 0.0"));
                }
            }
            "real_word_error_likelihood" => {
                self.likelihood = f64::from(options::float(field)?);
                if self.likelihood <= 0.0 {
                    return Err(illegal("real_word_error_likelihood must be > 0.0"));
                }
            }
            "gram_size" => self.gram_size = Some(at_least_one(field, "gramSize")?),
            "token_limit" => self.token_limit = at_least_one(field, "token_limit")?,
            "force_unigrams" => self.single_words = crate::search::request::flag(field)?,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// A whole number above 0, which OpenSearch calls `name`.
fn at_least_one(field: &Field, name: &str) -> Result<usize, IndexError> {
    let number = usize::try_from(options::whole(field)?).ok();
    let refused = || illegal(&format!("{name} must be >= 1"));
    number.filter(|number| *number > 0).ok_or_else(refused)
}

/// The last model of `params`; the default without one.
fn smoothing(params: &[Field]) -> Result<Smoothing, IndexError> {
    let mut model = Smoothing::default();
    for field in params {
        let Some(values) = field.value.fields() else {
            let (token, name) = (field.value.token(), &field.name);
            let reason = format!("[smoothing] unknown token [{token}] after [{name}]");
            return Err(IndexError::parsing(reason, field.value.pos));
        };
        // The last value of `name`, or `default`.
        let number = |name: &str, default: f64| {
            let given = values.iter().rev();
            let mut given = given.filter(|value| value.name == name && is_value(&value.value));
            given.next().map_or(Ok(default), options::double)
        };
        model = match field.name.as_str() {
            "laplace" => Smoothing::Laplace {
                alpha: number("alpha", 0.5)?,
            },
            "stupid_backoff" => Smoothing::StupidBackoff {
                discount: number("discount", 0.4)?,
            },
            "linear" => linear(values)?,
            name => {
                let reason = format!("suggester[phrase] doesn't support object field [{name}]");
                return Err(illegal(&reason));
            }
        };
    }
    Ok(model)
}

fn linear(values: &[Field]) -> Result<Smoothing, IndexError> {
    let (mut trigram, mut bigram, mut unigram) = (0.0, 0.0, 0.0);
    for field in values {
        let of = match field.name.as_str() {
            "trigram_lambda" => &mut trigram,
            "bigram_lambda" => &mut bigram,
            "unigram_lambda" => &mut unigram,
            name => {
                let what = "suggester[phrase][smoothing][linear] doesn't support field";
                return Err(illegal(&format!("{what} [{name}]")));
            }
        };
        *of = options::double(field)?;
        if *of < 0.0 {
            return Err(illegal(&format!("{} must be positive", field.name)));
        }
    }
    let sum: f64 = trigram + bigram + unigram;
    if (sum - 1.0).abs() > 0.001 {
        return Err(illegal("linear smoothing lambdas must sum to 1"));
    }
    Ok(Smoothing::Linear {
        trigram: trigram / sum,
        bigram: bigram / sum,
        unigram: unigram / sum,
    })
}

/// `pre_tag` and `post_tag` of `highlight`.
fn tags(params: &[Field]) -> Result<Option<(String, String)>, IndexError> {
    let (mut before, mut after) = (None, None);
    for field in params.iter().filter(|field| is_value(&field.value)) {
        let of = match field.name.as_str() {
            "pre_tag" => &mut before,
            "post_tag" => &mut after,
            name => {
                let reason = format!("suggester[phrase][highlight] doesn't support field [{name}]");
                return Err(IndexError::parsing(reason, field.value.pos));
            }
        };
        *of = Some(options::text(&field.value));
    }
    match (before, after) {
        (Some(before), Some(after)) => Ok(Some((before, after))),
        (None, None) => Ok(None),
        _ => Err(illegal(
            "Pre and post tag must both be null or both not be null.",
        )),
    }
}

/// Refuses `collate`, which needs templates, when it has a query.
fn collate(params: &[Field]) -> Result<(), IndexError> {
    for field in params {
        let (name, pos) = (field.name.as_str(), field.value.pos);
        let reason = match name {
            "query" => "[collate] is not supported by Edgewit yet: it needs search templates",
            "prune" if !matches!(field.value.kind, Kind::Bool(_)) => {
                "suggester[phrase][collate] prune must be either 'true' or 'false'"
            }
            "params" | "prune" => continue,
            _ => {
                let reason = format!("suggester[phrase][collate] doesn't support field [{name}]");
                return Err(IndexError::parsing(reason, pos));
            }
        };
        return Err(IndexError::parsing(reason, pos));
    }
    Ok(())
}
