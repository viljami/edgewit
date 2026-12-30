//! `intervals` as a request gives it.

use super::{Filter, Intervals, Like, Mode, Rule, Together};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    object_shape::Stopped,
    painless::{self, Definition},
    search::{
        fuzzy::Fuzziness,
        lucene_regex,
        params::{expected, failed, flag, object, refused, required, string, unbuilt, whole},
        query::{self, Query},
        term_pattern::Kind as Pattern,
    },
    suggest,
};

const NAME: &str = "intervals";

/// Parses `{"intervals": {"text": {"match": {"query": "my food", "max_gaps": 0}, "boost": 2}}}` with one of the rules
/// `match`, `any_of`, `all_of`, `prefix`, `wildcard`, `regexp` and `fuzzy`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for other than one field with one rule, `x_content_parse_exception` for a parameter
/// that a rule does not have or one of the wrong kind, and `illegal_argument_exception` without one that it needs.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let fields = query::object(NAME, body)?;
    let field = fields
        .first()
        .ok_or_else(|| expected("FIELD_NAME", "END_OBJECT", body))?;
    let params = start(&field.value)?;
    let mut found: Option<(&str, Rule)> = None;
    let mut boost = 1.0;
    for param in params {
        match (param.name.as_str(), &found) {
            ("_name", _) => {}
            ("boost", _) => boost = query::boost(NAME, &param.value)?,
            (name, Some((first, _))) => {
                return Err(IndexError::parsing(
                    format!(
                        "Only one interval rule can be specified, found [{first}] and [{name}]"
                    ),
                    param.pos,
                ));
            }
            (name, None) => found = Some((name, rule(param)?)),
        }
    }
    if let Some(second) = fields.get(1) {
        return Err(not_the_end(second));
    }
    let Some((_, rule)) = found else {
        return Err(IndexError::parsing(
            "Missing intervals from interval query definition",
            body.end,
        ));
    };
    Ok(Query::Intervals(Intervals {
        field: field.name.clone(),
        rule,
        boost,
    }))
}

fn start(node: &Node) -> Result<&[Field], IndexError> {
    node.fields()
        .ok_or_else(|| expected("START_OBJECT", node.token(), node))
}

/// The error for `field` in an object that takes one.
fn not_the_end(field: &Field) -> IndexError {
    IndexError::parsing("Expected [END_OBJECT] but got [FIELD_NAME]", field.pos)
}

/// The one member of an object.
fn only(node: &Node) -> Result<&Field, IndexError> {
    let fields = node.fields().unwrap_or_default();
    fields
        .first()
        .ok_or_else(|| IndexError::parsing("Expected [FIELD_NAME] but got [END_OBJECT]", node.end))
}

/// The one rule of an object.
fn one_rule(node: &Node) -> Result<Rule, IndexError> {
    let rule = rule(only(node)?)?;
    match node.fields().unwrap_or_default().get(1) {
        Some(second) => Err(not_the_end(second)),
        None => Ok(rule),
    }
}

fn rule(param: &Field) -> Result<Rule, IndexError> {
    let body = &param.value;
    match param.name.as_str() {
        "match" => words(body),
        "any_of" => any_of(body),
        "all_of" => all_of(body),
        "prefix" => prefix(body),
        "wildcard" => wildcard(body),
        "regexp" => regexp(body),
        "fuzzy" => fuzzy(body),
        other => Err(IndexError::parsing(
            format!(
                "Unknown interval type [{other}], expecting one of [match, any_of, all_of, prefix, wildcard, regexp]"
            ),
            param.pos,
        )),
    }
}

/// `max_gaps`, `mode` and the older `ordered`, which goes before `mode`.
#[derive(Default)]
struct Order {
    max_gaps: Option<i32>,
    mode: Option<String>,
    ordered: Option<bool>,
}

impl Order {
    /// Reads `param`; `false` for one of another name.
    fn set(&mut self, rule: &str, param: &Field) -> Result<bool, IndexError> {
        match param.name.as_str() {
            "max_gaps" => self.max_gaps = Some(whole(rule, param)?),
            "mode" => self.mode = Some(string(rule, param)?),
            "ordered" => self.ordered = Some(flag(rule, param)?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn finish(&self, rule: &str) -> Result<Together, IndexError> {
        let mode = match (self.ordered, &self.mode) {
            (Some(true), _) => Mode::Ordered,
            (Some(false), _) | (None, None) => Mode::Unordered,
            (None, Some(name)) => match name.to_lowercase().as_str() {
                "ordered" => Mode::Ordered,
                "unordered" => Mode::Unordered,
                "unordered_no_overlap" => Mode::UnorderedNoOverlap,
                _ => {
                    let why = format!("no mode can be parsed from ordinal {name}");
                    return Err(unbuilt(rule, IndexError::illegal_argument(why)));
                }
            },
        };
        Ok(Together {
            max_gaps: self.max_gaps.unwrap_or(-1),
            mode,
        })
    }
}

fn words(body: &Node) -> Result<Rule, IndexError> {
    const RULE: &str = "match";
    let (mut query, mut analyzer, mut use_field, mut filter) = (None, None, None, None);
    let mut order = Order::default();
    for param in object(RULE, body)? {
        match param.name.as_str() {
            "query" => query = Some(string(RULE, param)?),
            "analyzer" => analyzer = Some(string(RULE, param)?),
            "use_field" => use_field = Some(string(RULE, param)?),
            "filter" => filter = Some(filtered(RULE, param)?),
            _ if order.set(RULE, param)? => {}
            _ => return Err(unknown(RULE, param)),
        }
    }
    Ok(Rule::Match {
        query: required(query, "query")?,
        together: order.finish(RULE)?,
        analyzer,
        use_field,
        filter,
    })
}

fn any_of(body: &Node) -> Result<Rule, IndexError> {
    const RULE: &str = "any_of";
    let (mut rules, mut filter) = (None, None);
    for param in object(RULE, body)? {
        match param.name.as_str() {
            "intervals" => rules = Some(all(RULE, param)?),
            "filter" => filter = Some(filtered(RULE, param)?),
            _ => return Err(unknown(RULE, param)),
        }
    }
    let rules = required(rules, "intervals")?;
    Ok(Rule::AnyOf { rules, filter })
}

fn all_of(body: &Node) -> Result<Rule, IndexError> {
    const RULE: &str = "all_of";
    let (mut rules, mut filter) = (None, None);
    let mut order = Order::default();
    for param in object(RULE, body)? {
        match param.name.as_str() {
            "intervals" => rules = Some(all(RULE, param)?),
            "filter" => filter = Some(filtered(RULE, param)?),
            _ if order.set(RULE, param)? => {}
            _ => return Err(unknown(RULE, param)),
        }
    }
    Ok(Rule::AllOf {
        rules: required(rules, "intervals")?,
        together: order.finish(RULE)?,
        filter,
    })
}

/// The rules of a list, or the one that is not in a list.
fn all(name: &str, param: &Field) -> Result<Vec<Rule>, IndexError> {
    let rules = match &param.value.kind {
        Kind::Object(_) => one_rule(&param.value).map(|rule| vec![rule]),
        Kind::Array(items) => {
            let rules = items.iter().map(|item| match item.kind {
                Kind::Object(_) => one_rule(item),
                _ => Err(expected("FIELD_NAME", item.token(), item)),
            });
            rules.collect()
        }
        _ => return Err(refused(name, param)),
    };
    rules.map_err(|why| failed_within(name, param, why))
}

/// `{"before": {"match": …}}`: how the places lie to those of a rule.
fn filtered(name: &str, param: &Field) -> Result<Box<Filter>, IndexError> {
    let Kind::Object(fields) = &param.value.kind else {
        return Err(refused(name, param));
    };
    let read = || {
        let first = only(&param.value)?;
        let filter = if first.name == "script" {
            Filter::Script(script(&first.value)?)
        } else {
            start(&first.value)?;
            Filter::Lies {
                relation: first.name.to_lowercase(),
                rule: one_rule(&first.value)?,
            }
        };
        match fields.get(1) {
            Some(second) => Err(not_the_end(second)),
            None => Ok(Box::new(filter)),
        }
    };
    read().map_err(|why| failed_within(name, param, why))
}

/// The error for `param` of the rule `name`, where the reader stood when `why` stopped it.
fn failed_within(name: &str, param: &Field, why: IndexError) -> IndexError {
    let at = why.place().unwrap_or(param.value.pos);
    let what = format!("failed to parse field [{}]", param.name);
    IndexError::x_content(at, name, &what, Some(why))
}

fn script(node: &Node) -> Result<Definition, IndexError> {
    if node.fields().is_none() {
        let why = format!("Expected START_OBJECT but was: {}", node.token());
        return Err(IndexError::x_content(node.pos, "script", &why, None));
    }
    painless::read(node).map_err(|Stopped { at, error }| error.read_at(at))
}

fn prefix(body: &Node) -> Result<Rule, IndexError> {
    const RULE: &str = "prefix";
    let (mut text, mut analyzer, mut use_field) = (None, None, None);
    for param in object(RULE, body)? {
        match param.name.as_str() {
            "prefix" => text = Some(string(RULE, param)?),
            "analyzer" => analyzer = Some(string(RULE, param)?),
            "use_field" => use_field = Some(string(RULE, param)?),
            _ => return Err(unknown(RULE, param)),
        }
    }
    Ok(Rule::Like {
        like: Like::Pattern {
            kind: Pattern::Prefix,
            case_insensitive: false,
            max_expansions: None,
        },
        text: required(text, "prefix")?,
        analyzer,
        use_field,
    })
}

/// `max_expansions`, of which OpenSearch takes one below 1 as none.
fn max_expansions(rule: &str, param: &Field) -> Result<Option<usize>, IndexError> {
    let most = usize::try_from(whole(rule, param)?).unwrap_or(0);
    Ok(Some(most).filter(|most| *most > 0))
}

fn wildcard(body: &Node) -> Result<Rule, IndexError> {
    const RULE: &str = "wildcard";
    let (mut text, mut analyzer, mut use_field, mut most) = (None, None, None, None);
    for param in object(RULE, body)? {
        match param.name.as_str() {
            "pattern" => text = Some(string(RULE, param)?),
            "analyzer" => analyzer = Some(string(RULE, param)?),
            "use_field" => use_field = Some(string(RULE, param)?),
            "max_expansions" => most = max_expansions(RULE, param)?,
            _ => return Err(unknown(RULE, param)),
        }
    }
    Ok(Rule::Like {
        like: Like::Pattern {
            kind: Pattern::Wildcard,
            case_insensitive: false,
            max_expansions: most,
        },
        text: required(text, "pattern")?,
        analyzer,
        use_field,
    })
}

fn regexp(body: &Node) -> Result<Rule, IndexError> {
    const RULE: &str = "regexp";
    let (mut text, mut use_field, mut most) = (None, None, None);
    let (mut flags, mut value, mut case_insensitive) = (None, None, false);
    for param in object(RULE, body)? {
        match param.name.as_str() {
            "pattern" => text = Some(string(RULE, param)?),
            "use_field" => use_field = Some(string(RULE, param)?),
            "max_expansions" => most = max_expansions(RULE, param)?,
            "case_insensitive" => case_insensitive = flag(RULE, param)?,
            "flags" => flags = Some(string(RULE, param)?),
            "flags_value" => value = Some(whole(RULE, param)?),
            _ => return Err(unknown(RULE, param)),
        }
    }
    let text = required(text, "pattern")?;
    let flags = match (value, flags) {
        (Some(value), _) => value.cast_unsigned(),
        (None, Some(flags)) => lucene_regex::parse_flags(&flags)
            .map_err(|why| unbuilt(RULE, IndexError::illegal_argument(why)))?,
        (None, None) => lucene_regex::ALL,
    };
    Ok(Rule::Like {
        like: Like::Pattern {
            kind: Pattern::Regexp(lucene_regex::Rules {
                flags,
                ..Default::default()
            }),
            case_insensitive,
            max_expansions: most,
        },
        text,
        analyzer: None,
        use_field,
    })
}

fn fuzzy(body: &Node) -> Result<Rule, IndexError> {
    const RULE: &str = "fuzzy";
    let (mut text, mut analyzer, mut use_field) = (None, None, None);
    let (mut fuzziness, mut prefix_length, mut transpositions) = (Fuzziness::default(), 0, true);
    for param in object(RULE, body)? {
        match param.name.as_str() {
            "term" => text = Some(string(RULE, param)?),
            "analyzer" => analyzer = Some(string(RULE, param)?),
            "use_field" => use_field = Some(string(RULE, param)?),
            "prefix_length" => prefix_length = whole(RULE, param)?,
            "transpositions" => transpositions = flag(RULE, param)?,
            "fuzziness" => {
                let (Kind::String(_) | Kind::Number(_)) = &param.value.kind else {
                    return Err(refused(RULE, param));
                };
                fuzziness = Fuzziness::parse(&param.value.as_text())
                    .map_err(|why| failed(RULE, param, why))?;
            }
            _ => return Err(unknown(RULE, param)),
        }
    }
    Ok(Rule::Like {
        like: Like::Fuzzy {
            fuzziness,
            prefix_length,
            transpositions,
        },
        text: required(text, "term")?,
        analyzer,
        use_field,
    })
}

/// The error for a parameter that `rule` does not have.
fn unknown(rule: &str, param: &Field) -> IndexError {
    suggest::unknown_among(rule, param, &suggest::known::rule(rule)).read_at(param.value.pos)
}
