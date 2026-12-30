//! A `function_score` as the request has it.

use serde_json::Value;

use super::{
    BoostMode, Function, FunctionScore, NAME, Rule, ScoreMode, decay, field_value, random,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    painless,
    search::{
        compile::text,
        query::{self, Query, float, object},
    },
    suggest,
};

/// Parses `{"function_score": {"query": {…}, "functions": […]}}`, or with one function in place of the list.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for what it does not know or two ways to give functions at once,
/// `illegal_argument_exception` for an unknown mode or a negative weight, and those of the queries.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut read = Reading {
        query: None,
        functions: Vec::new(),
        single: None,
        listed: false,
    };
    let mut scored = FunctionScore {
        query: Query::MatchAll { boost: 1.0 },
        functions: Vec::new(),
        score_mode: ScoreMode::Multiply,
        boost_mode: BoostMode::Multiply,
        max_boost: f32::MAX,
        min_score: None,
        boost: 1.0,
    };
    for param in object(NAME, body)? {
        let at = |error: IndexError| error.read_at(param.value.pos);
        match (param.name.as_str(), &param.value.kind) {
            (_, Kind::Null) => {}
            (_, Kind::Object(_)) => read.object(param)?,
            (_, Kind::Array(items)) => read.list(param, items)?,
            ("score_mode", _) => scored.score_mode = ScoreMode::parse(&word(param)).map_err(at)?,
            ("boost_mode", _) => scored.boost_mode = BoostMode::parse(&word(param)).map_err(at)?,
            ("max_boost", _) => scored.max_boost = float(NAME, param)?,
            ("min_score", _) => scored.min_score = Some(float(NAME, param)?),
            ("boost", _) => scored.boost = query::boost(NAME, &param.value)?,
            ("_name", _) => {}
            _ => read.weight(param)?,
        }
    }
    if let Some(query) = read.query {
        scored.query = query;
    }
    scored.functions = read.functions;
    Ok(Query::FunctionScore(Box::new(scored)))
}

fn word(param: &Field) -> String {
    text(&param.value.to_value())
}

fn failed(at: &Field, why: &str) -> IndexError {
    IndexError::parsing(
        format!("failed to parse [{NAME}] query. {why}"),
        at.value.pos,
    )
}

/// What the parameters before one leave it to be.
struct Reading {
    query: Option<Query>,
    functions: Vec<Function>,
    /// The name of the function given without a list.
    single: Option<String>,
    listed: bool,
}

impl Reading {
    fn object(&mut self, param: &Field) -> Result<(), IndexError> {
        if param.name == "query" {
            if self.query.is_some() {
                return Err(failed(param, "[query] is already defined."));
            }
            self.query = Some(query::parse(&param.value)?);
            return Ok(());
        }
        self.one(param)?;
        let (rule, name) = rule(param)?;
        self.functions.push(Function {
            filter: None,
            rule,
            weight: None,
            name,
        });
        Ok(())
    }

    fn weight(&mut self, param: &Field) -> Result<(), IndexError> {
        self.one(param)?;
        if param.name != "weight" {
            return Err(failed(
                param,
                &format!("field [{}] is not supported", param.name),
            ));
        }
        self.functions.push(Function {
            filter: None,
            rule: Rule::One,
            weight: Some(weight(param)?),
            name: None,
        });
        Ok(())
    }

    /// Checks that the function `param` is the first.
    fn one(&mut self, param: &Field) -> Result<(), IndexError> {
        let now = &param.name;
        if let Some(single) = &self.single {
            let why = format!(
                "already found function [{single}], now encountering [{now}]. use [functions] array if you want to define \
                 several functions."
            );
            return Err(failed(param, &why));
        }
        if self.listed {
            return Err(both(param, "[functions] array"));
        }
        self.single = Some(now.clone());
        Ok(())
    }

    fn list(&mut self, param: &Field, items: &[Node]) -> Result<(), IndexError> {
        if param.name != "functions" {
            return Err(failed(
                param,
                &format!("array [{}] is not supported", param.name),
            ));
        }
        if let Some(single) = &self.single {
            return Err(both(param, &format!("[{single}]")));
        }
        self.listed = true;
        for item in items {
            self.functions.push(function(item)?);
        }
        Ok(())
    }
}

/// The refusal of `param` after `found`: a list and a single function.
fn both(param: &Field, found: &str) -> IndexError {
    let why = format!(
        "[you can either define [functions] array or a single function, not both. already found {found}, now \
         encountering [{}].]",
        param.name
    );
    failed(param, &why)
}

/// One of the `functions`.
fn function(item: &Node) -> Result<Function, IndexError> {
    let Some(params) = item.fields() else {
        // OpenSearch has the three names in this order.
        let why = format!(
            "failed to parse [START_OBJECT]. malformed query, expected a [{}] while parsing functions but got a [{NAME}] \
             instead",
            item.token()
        );
        return Err(IndexError::parsing(why, item.pos));
    };
    let (mut filter, mut found, mut own_weight, mut name) = (None, None, None, None);
    for param in params {
        match (param.name.as_str(), &param.value.kind) {
            ("filter", Kind::Object(_)) => filter = Some(query::parse(&param.value)?),
            (now, Kind::Object(_)) => {
                if let Some((before, _)) = &found {
                    return Err(IndexError::parsing(
                        format!(
                            "failed to parse function_score functions. already found [{before}], now encountering [{now}]."
                        ),
                        param.value.pos,
                    ));
                }
                found = Some((now, rule(param)?));
            }
            // OpenSearch passes over lists.
            (_, Kind::Array(_) | Kind::Null) => {}
            ("weight", _) => own_weight = Some(weight(param)?),
            ("_name", _) => name = Some(word(param)),
            (other, _) => return Err(failed(param, &format!("field [{other}] is not supported"))),
        }
    }
    let (rule, inner_name) = match (found, own_weight) {
        (Some((_, found)), _) => found,
        (None, Some(_)) => (Rule::One, None),
        (None, None) => {
            return Err(IndexError::parsing(
                format!(
                    "failed to parse [{NAME}] query. an entry in functions list is missing a function."
                ),
                item.end,
            ));
        }
    };
    Ok(Function {
        filter,
        rule,
        weight: own_weight,
        name: name.or(inner_name),
    })
}

/// The function `param`, and its `_name`.
fn rule(param: &Field) -> Result<(Rule, Option<String>), IndexError> {
    let params = param.value.fields().unwrap_or_default();
    let name = params.iter().find(|field| field.name == "_name");
    let rule = match param.name.as_str() {
        field_value::NAME => Rule::FieldValue(field_value::parse(&param.value)?),
        random::NAME => Rule::Random(random::parse(params)?),
        "script_score" => {
            let mut script = None;
            for param in params {
                if param.name != "script" {
                    let why = format!("script_score query does not support [{}]", param.name);
                    return Err(IndexError::parsing(why, param.value.pos));
                }
                script = Some(painless::read(&param.value).map_err(|why| *why.error)?);
            }
            Rule::Script(script.ok_or_else(|| {
                IndexError::parsing("script_score requires 'script' field", param.value.end)
            })?)
        }
        other => {
            let shape = decay::Shape::named(other).ok_or_else(|| {
                let at = param.value.pos;
                // OpenSearch's words, whatever the name.
                let what = format!(
                    "unknown query [{NAME}] did you mean any of [random_score, script_score]?"
                );
                IndexError::parsing(what, at).with_caused_by(suggest::not_found(other, at))
            })?;
            Rule::Decay(decay::parse(shape, &param.value)?)
        }
    };
    Ok((rule, name.map(word)))
}

fn weight(param: &Field) -> Result<f32, IndexError> {
    let weight = float(NAME, param)?;
    if weight < 0.0 {
        return Err(IndexError::illegal_argument(
            "[weight] cannot be negative for a filtering function",
        ));
    }
    Ok(weight)
}

impl ScoreMode {
    fn parse(name: &str) -> Result<Self, IndexError> {
        Ok(match name.to_lowercase().as_str() {
            "multiply" => Self::Multiply,
            "sum" => Self::Sum,
            "avg" => Self::Avg,
            "first" => Self::First,
            "max" => Self::Max,
            "min" => Self::Min,
            _ => return Err(no_constant("FunctionScoreQuery.ScoreMode", name)),
        })
    }
}

impl BoostMode {
    fn parse(name: &str) -> Result<Self, IndexError> {
        Ok(match name.to_lowercase().as_str() {
            "multiply" => Self::Multiply,
            "replace" => Self::Replace,
            "sum" => Self::Sum,
            "avg" => Self::Avg,
            "max" => Self::Max,
            "min" => Self::Min,
            _ => return Err(no_constant("CombineFunction", name)),
        })
    }
}

/// Java's refusal of `name` for one of the enum `kind` of OpenSearch's functions.
pub fn no_constant(kind: &str, name: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "No enum constant org.opensearch.common.lucene.search.function.{kind}.{}",
        name.to_uppercase()
    ))
}

/// A number as Java's `doubleValue` reads it, from a number or a text.
pub fn double(value: &Value) -> Result<f64, IndexError> {
    let text = text(value);
    value
        .as_f64()
        .or_else(|| text.trim().parse().ok())
        .ok_or_else(|| IndexError::number_format(&text))
}
