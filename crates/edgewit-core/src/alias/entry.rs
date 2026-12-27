//! One action on aliases as a body has it, read with the errors of OpenSearch's parser: for `POST /_aliases` and for the
//! `alias` action of an index policy.

use serde_json::Value;

use super::KEYS;
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node, Pos},
    search::{
        given,
        params::{failed, item, refused, unbuilt},
    },
    suggest,
};

const PARSER: &str = "alias_action";

/// What an action does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Add,
    Remove,
    RemoveIndex,
}

impl Verb {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "add" => Self::Add,
            "remove" => Self::Remove,
            "remove_index" => Self::RemoveIndex,
            _ => return None,
        })
    }
}

/// An error, and where in the body the parser was then.
#[derive(Debug, PartialEq)]
pub struct Misread {
    pub why: Box<IndexError>,
    pub at: Pos,
}

fn misread(why: IndexError, at: Pos) -> Misread {
    Misread {
        why: Box::new(why),
        at,
    }
}

/// An action with the fields that were given.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub verb: Verb,
    pub indices: Vec<String>,
    pub aliases: Vec<String>,
    /// The settings of an alias to add.
    pub settings: Vec<(String, Value)>,
    pub must_exist: Option<bool>,
}

/// Reads one action. The error comes with the place where the parser was.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for what is no action, and for a field that the action does not have or
/// cannot read.
pub fn read(node: &Node) -> Result<Entry, Misread> {
    let Some(fields) = node.fields() else {
        // The parser is one token further.
        let what = "Expected START_OBJECT but was: END_ARRAY";
        let at = Pos {
            col: node.end.col + 1,
            ..node.end
        };
        return Err(misread(IndexError::x_content(at, PARSER, what, None), at));
    };
    let mut entries = Vec::new();
    for action in fields {
        let at = action.value.pos;
        let Some(verb) = Verb::named(&action.name) else {
            return Err(misread(suggest::unknown_field(PARSER, action), at));
        };
        let Some(given) = action.value.fields() else {
            return Err(misread(refused(PARSER, action), at));
        };
        let mut entry = Entry::of(verb);
        for field in given {
            entry
                .take(&action.name, field)
                .map_err(|Misread { why, at }| {
                    let what = format!("failed to parse field [{}]", action.name);
                    misread(IndexError::x_content(at, PARSER, &what, Some(*why)), at)
                })?;
        }
        entries.push(entry);
    }
    let why = match (entries.pop(), entries.is_empty()) {
        (Some(entry), true) => return Ok(entry),
        (Some(_), false) => {
            let many = "Too many operations declared on operation entry";
            unbuilt(PARSER, IndexError::illegal_argument(many))
        }
        (None, _) => IndexError::illegal_argument("[alias_action] malformed action"),
    };
    Err(misread(why, node.end))
}

impl Entry {
    const fn of(verb: Verb) -> Self {
        Self {
            verb,
            indices: Vec::new(),
            aliases: Vec::new(),
            settings: Vec::new(),
            must_exist: None,
        }
    }

    /// Takes a `field` of the action `name`.
    fn take(&mut self, name: &str, field: &Field) -> Result<(), Misread> {
        let pos = field.value.pos;
        let wrong = |why: IndexError| misread(failed(name, field, why), pos);
        match (field.name.as_str(), self.verb) {
            ("index" | "indices", _) => read_names(&mut self.indices, name, field),
            ("alias" | "aliases", Verb::RemoveIndex) => {
                read_names(&mut Vec::new(), name, field)?;
                let why = format!("[{}] is unsupported for [REMOVE_INDEX]", field.name);
                Err(wrong(IndexError::illegal_argument(why)))
            }
            ("alias" | "aliases", _) => read_names(&mut self.aliases, name, field),
            ("must_exist", Verb::Remove) => {
                self.must_exist = Some(read_flag(name, field)?);
                Ok(())
            }
            (key, Verb::Add) if KEYS.contains(&key) => {
                let value = match key {
                    "is_write_index" | "is_hidden" => read_flag(name, field)?.into(),
                    "filter" if matches!(field.value.kind, Kind::Object(_)) => {
                        field.value.to_value()
                    }
                    "filter" => return Err(misread(refused(name, field), pos)),
                    _ => match field.value.kind {
                        Kind::String(_) | Kind::Number(_) => field.value.as_text().into(),
                        _ => return Err(misread(refused(name, field), pos)),
                    },
                };
                self.settings.push((key.to_owned(), value));
                Ok(())
            }
            _ => Err(misread(suggest::unknown_field(name, field), pos)),
        }
    }
}

fn read_flag(name: &str, field: &Field) -> Result<bool, Misread> {
    let pos = field.value.pos;
    match field.value.kind {
        Kind::Bool(_) | Kind::String(_) => {
            given::flag(&field.value).map_err(|why| misread(failed(name, field, why), pos))
        }
        _ => Err(misread(refused(name, field), pos)),
    }
}

/// Reads the one name in `alias` or `index`, or the list in `aliases` or `indices`, of the action `name`.
fn read_names(names: &mut Vec<String>, name: &str, field: &Field) -> Result<(), Misread> {
    let key = field.name.as_str();
    let takes_list = matches!(key, "aliases" | "indices");
    let at = field.value.closes();
    let illegal = |why: String| {
        let what = format!("failed to parse field [{key}]");
        let why = IndexError::illegal_argument(why);
        misread(IndexError::x_content(at, name, &what, Some(why)), at)
    };
    let given = match &field.value.kind {
        Kind::Array(items) if takes_list => {
            let mut texts = Vec::new();
            for one in items {
                let at = one.pos;
                let what = format!("failed to parse field [{key}]");
                let wrong = |why| misread(IndexError::x_content(at, name, &what, Some(why)), at);
                texts.push(item(one).map_err(wrong)?);
            }
            texts
        }
        Kind::String(text) => vec![text.clone()],
        _ => return Err(misread(refused(name, field), field.value.pos)),
    };
    if !names.is_empty() {
        let (one, many) = if key.starts_with("alias") {
            ("alias", "aliases")
        } else {
            ("index", "indices")
        };
        return Err(illegal(format!(
            "Only one of [{one}] and [{many}] is supported"
        )));
    }
    if given.is_empty() {
        return Err(illegal(format!("[{key}] can't be empty")));
    }
    if given.iter().any(String::is_empty) {
        let verb = if takes_list { "contain" } else { "be" };
        return Err(illegal(format!("[{key}] can't {verb} empty string")));
    }
    *names = given;
    Ok(())
}

#[cfg(test)]
mod tests;
