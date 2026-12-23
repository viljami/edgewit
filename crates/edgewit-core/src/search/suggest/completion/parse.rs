//! The options of a `completion` suggester.

use super::{
    super::options::{Shape, is_value, text},
    Completion, Fuzzy,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind},
    search::{fuzzy::Fuzziness, lucene_regex, rescore},
};

/// The most states that an automaton may have.
const MOST_STATES: i64 = 1_000_000;

/// Parses the options of a `completion` suggester.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an option it does not have and for a value of another kind or out of
/// range, and those of [`Shape`].
pub fn parse(params: &[Field]) -> Result<(Shape, Completion), IndexError> {
    let on = Parser("completion");
    let (mut shape, mut completion) = (Shape::default(), Completion::default());
    for field in params {
        match (field.name.as_str(), &field.value.kind) {
            ("field" | "analyzer", Kind::String(_))
            | ("size" | "shard_size", Kind::Number(_) | Kind::String(_)) => {
                shape.read(field).map_err(|err| on.failed(field, err))?;
            }
            ("fuzzy", Kind::Bool(flag)) => completion.fuzzy = flag.then(Fuzzy::default),
            ("fuzzy", Kind::Object(params)) => {
                let mut fuzzy = Fuzzy::default();
                on.each(field, params, |param| read_fuzzy(&mut fuzzy, param))?;
                completion.fuzzy = Some(fuzzy);
            }
            ("regex", Kind::Object(params)) => {
                on.each(field, params, |param| {
                    read_regex(&mut completion.flags, param)
                })?;
            }
            ("skip_duplicates", _) => completion.skip_duplicates = on.flag(field)?,
            ("contexts" | "context", Kind::Object(_)) => {
                completion.contexts = Some(field.value.to_text());
            }
            (
                "field" | "analyzer" | "size" | "shard_size" | "fuzzy" | "regex" | "contexts"
                | "context",
                _,
            ) => return Err(on.other_kind(field)),
            _ => return Err(on.unknown(field)),
        }
    }
    Ok((shape.whole(params)?, completion))
}

fn read_fuzzy(fuzzy: &mut Fuzzy, field: &Field) -> Result<(), IndexError> {
    let on = Parser("fuzzy");
    match field.name.as_str() {
        "fuzziness" => {
            if !is_value(&field.value) || matches!(field.value.kind, Kind::Bool(_)) {
                return Err(on.failed_alone(field));
            }
            let text = text(&field.value);
            let fuzziness = Fuzziness::parse(&text).map_err(|err| on.failed(field, err))?;
            // As in OpenSearch, `AUTO` is of the length of its own name.
            fuzzy.edits = fuzziness.distance(&text);
        }
        "transpositions" => fuzzy.transpositions = on.flag(field)?,
        "unicode_aware" => fuzzy.unicode_aware = on.flag(field)?,
        "min_length" => fuzzy.min_length = on.length(field, "fuzzyMinLength")?,
        "prefix_length" => fuzzy.prefix_length = on.length(field, "fuzzyPrefixLength")?,
        "max_determinized_states" => on.states(field)?,
        _ => return Err(on.unknown(field)),
    }
    Ok(())
}

/// Reads an option of a regular expression, whose syntax has these `flags`.
fn read_regex(flags: &mut Option<u32>, field: &Field) -> Result<(), IndexError> {
    let on = Parser("regex");
    match (field.name.as_str(), &field.value.kind) {
        ("flags", Kind::String(names)) => {
            let read = lucene_regex::parse_flags(names).map_err(IndexError::illegal_argument);
            *flags = Some(read.map_err(|err| on.failed(field, err))?);
        }
        ("flags", Kind::Number(_)) => {
            let number = on.whole(field)?;
            *flags = Some(u32::try_from(number).unwrap_or(u32::MAX));
        }
        ("flags", _) => return Err(on.failed_alone(field)),
        ("max_determinized_states", _) => on.states(field)?,
        _ => return Err(on.unknown(field)),
    }
    Ok(())
}

/// One of OpenSearch's parsers, by the name that its errors have.
pub struct Parser(pub &'static str);

impl Parser {
    /// Reads each of `params`, the value of `field`. An error is where the option that does not parse has its value.
    fn each(
        &self,
        field: &Field,
        params: &[Field],
        mut read: impl FnMut(&Field) -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        params.iter().try_for_each(|param| {
            read(param).map_err(|cause| {
                let what = format!("failed to parse field [{}]", field.name);
                IndexError::x_content(param.value.pos, self.0, &what, Some(cause))
            })
        })
    }

    pub fn flag(&self, field: &Field) -> Result<bool, IndexError> {
        match &field.value.kind {
            Kind::Bool(flag) => Ok(*flag),
            Kind::String(text) => text.parse().map_err(|_| {
                let reason = format!(
                    "Failed to parse value [{text}] as only [true] or [false] are allowed."
                );
                self.failed(field, IndexError::illegal_argument(reason))
            }),
            _ => Err(self.other_kind(field)),
        }
    }

    pub fn whole(&self, field: &Field) -> Result<i64, IndexError> {
        if !matches!(field.value.kind, Kind::Number(_) | Kind::String(_)) {
            return Err(self.other_kind(field));
        }
        rescore::whole(field).map_err(|err| self.failed(field, err))
    }

    /// A number that is not below 0, which OpenSearch calls `name`.
    fn length(&self, field: &Field, name: &str) -> Result<usize, IndexError> {
        usize::try_from(self.whole(field)?).map_err(|_| {
            let reason = format!("{name} must not be negative");
            self.failed(field, IndexError::illegal_argument(reason))
        })
    }

    /// Checks `max_determinized_states`, which has no effect: nothing here is made into states.
    fn states(&self, field: &Field) -> Result<(), IndexError> {
        let states = self.whole(field)?;
        let reason = if states < 0 {
            "maxDeterminizedStates must not be negative".to_owned()
        } else if states > MOST_STATES {
            format!("maxDeterminizedStates cannot exceed [{MOST_STATES}] but was [{states}]")
        } else {
            return Ok(());
        };
        Err(self.failed(field, IndexError::illegal_argument(reason)))
    }

    pub fn unknown(&self, field: &Field) -> IndexError {
        let what = format!("unknown field [{}]", field.name);
        IndexError::x_content(field.pos, self.0, &what, None)
    }

    pub fn other_kind(&self, field: &Field) -> IndexError {
        let (name, token) = (&field.name, field.value.token());
        let what = format!("{name} doesn't support values of type: {token}");
        IndexError::x_content(field.value.pos, self.0, &what, None)
    }

    fn failed_alone(&self, field: &Field) -> IndexError {
        let what = format!("failed to parse field [{}]", field.name);
        IndexError::x_content(field.value.pos, self.0, &what, None)
    }

    pub fn failed(&self, field: &Field, cause: IndexError) -> IndexError {
        let what = format!("failed to parse field [{}]", field.name);
        IndexError::x_content(field.value.pos, self.0, &what, Some(cause))
    }
}
