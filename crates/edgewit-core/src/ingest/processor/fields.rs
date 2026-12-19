//! Processors that move fields: `remove`, `remove_by_pattern`, `rename`, `copy` and `dot_expander`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/remove/>

use serde_json::{Map, Value};

use super::{Env, Flow, Step};
use crate::{
    catalog::glob_matches,
    error::IndexError,
    ingest::{
        config::Config,
        document::{Document, METADATA},
        mustache::Template,
    },
};

#[derive(Debug)]
enum Remove {
    Fields {
        fields: Vec<Template>,
        ignore_missing: bool,
    },
    AllBut(Vec<Template>),
}

/// Parses `remove`: `field` (one or a list) or `exclude_field`, and `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` when neither or both of `field` and `exclude_field` are set.
pub fn remove(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.take("field");
    let exclude = config.take("exclude_field");
    let ignore_missing = config.boolean("ignore_missing", false)?;
    let templates = |config: &mut Config, name: &str, value: Value| {
        let mut options = Config::new(
            config.kind(),
            None,
            Map::from_iter([(name.to_owned(), value)]),
        );
        options
            .strings(name)?
            .iter()
            .map(|text| {
                Template::parse(text).map_err(|error| config.error(Some(name), error.reason))
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let step = match (field, exclude) {
        (Some(field), None) => Remove::Fields {
            fields: templates(config, "field", field)?,
            ignore_missing,
        },
        (None, Some(exclude)) => Remove::AllBut(templates(config, "exclude_field", exclude)?),
        _ => {
            return Err(config.error(
                Some("field"),
                "[field] either field or exclude_field must be set",
            ));
        }
    };
    Ok(Box::new(step))
}

impl Step for Remove {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        match self {
            Self::Fields {
                fields,
                ignore_missing,
            } => {
                for field in fields {
                    let field = field.render(doc);
                    if field == "_index" {
                        return Err(IndexError::illegal_argument(format!(
                            "cannot remove metadata field [{field}]"
                        )));
                    }
                    if !doc.has(&field) {
                        if *ignore_missing {
                            continue;
                        }
                        return Err(IndexError::illegal_argument(format!(
                            "field [{field}] doesn't exist"
                        )));
                    }
                    doc.remove(&field)?;
                }
            }
            Self::AllBut(kept) => {
                let kept: Vec<String> = kept.iter().map(|field| field.render(doc)).collect();
                doc.ctx_mut()
                    .retain(|key, _| METADATA.contains(&key.as_str()) || kept.contains(key));
            }
        }
        Ok(Flow::Continue)
    }
}

#[derive(Debug)]
struct RemoveByPattern {
    patterns: Vec<String>,
    /// Whether the patterns name the fields to keep.
    keep: bool,
}

/// Parses `remove_by_pattern`: `field_pattern` or `exclude_field_pattern`, one pattern or a list.
///
/// # Errors
///
/// OpenSearch's `parse_exception` when neither or both are set, or a pattern starts with `_`.
pub fn remove_by_pattern(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let remove = config.take("field_pattern");
    let keep = config.take("exclude_field_pattern");
    let (name, value, keep) = match (remove, keep) {
        (Some(value), None) => ("field_pattern", value, false),
        (None, Some(value)) => ("exclude_field_pattern", value, true),
        _ => {
            return Err(config.error(
                Some("field_pattern"),
                "[field_pattern] either field_pattern or exclude_field_pattern must be set",
            ));
        }
    };
    let mut options = Config::new(
        config.kind(),
        None,
        Map::from_iter([(name.to_owned(), value)]),
    );
    let patterns = options
        .strings(name)
        .map_err(|error| config.error(Some(name), error.reason))?;
    let refused: Vec<String> = patterns
        .iter()
        .filter(|pattern| pattern.starts_with('_'))
        .enumerate()
        .map(|(at, pattern)| format!("{}: {name} [{pattern}] must not start with '_';", at + 1))
        .collect();
    if !refused.is_empty() {
        return Err(config.error(
            Some(name),
            format!("[{name}] Validation Failed: {}", refused.join("")),
        ));
    }
    Ok(Box::new(RemoveByPattern { patterns, keep }))
}

impl Step for RemoveByPattern {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        doc.ctx_mut().retain(|key, _| {
            if key.starts_with('_') {
                return true;
            }
            let matches = self
                .patterns
                .iter()
                .any(|pattern| glob_matches(pattern, key));
            matches == self.keep
        });
        Ok(Flow::Continue)
    }
}

#[derive(Debug)]
struct Move {
    from: Template,
    to: Template,
    ignore_missing: bool,
    replace: bool,
    /// Whether the source field goes: `rename`, or `copy` with `remove_source`.
    take: bool,
    kind: MoveKind,
}

/// Which processor moves a field: `copy` names its fields `source field` and `target field` in errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MoveKind {
    Rename,
    Copy,
}

/// Parses `rename`: `field`, `target_field`, `ignore_missing`, `override_target`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options.
pub fn rename(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(Box::new(Move {
        from: config.template("field")?,
        to: config.template("target_field")?,
        ignore_missing: config.boolean("ignore_missing", false)?,
        replace: config.boolean("override_target", false)?,
        take: true,
        kind: MoveKind::Rename,
    }))
}

/// Parses `copy`: `source_field`, `target_field`, `ignore_missing`, `override_target`, `remove_source`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options.
pub fn copy(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(Box::new(Move {
        from: config.template("source_field")?,
        to: config.template("target_field")?,
        ignore_missing: config.boolean("ignore_missing", false)?,
        replace: config.boolean("override_target", false)?,
        take: config.boolean("remove_source", false)?,
        kind: MoveKind::Copy,
    }))
}

impl Step for Move {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let from = self.from.render(doc);
        let to = self.to.render(doc);
        let copy = self.kind == MoveKind::Copy;
        let (source, target) = if copy {
            ("source field", "target field")
        } else {
            ("field", "field")
        };
        if !doc.has(&from) || (copy && doc.get(&from).is_ok_and(Value::is_null)) {
            if self.ignore_missing {
                return Ok(Flow::Continue);
            }
            return Err(IndexError::illegal_argument(format!(
                "{source} [{from}] doesn't exist"
            )));
        }
        if copy && from == to {
            return Err(IndexError::illegal_argument(
                "source field path and target field path cannot be same",
            ));
        }
        if doc.has(&to) && !self.replace {
            return Err(IndexError::illegal_argument(format!(
                "{target} [{to}] already exists"
            )));
        }
        let value = if self.take {
            doc.remove(&from)?
        } else {
            doc.get(&from)?.clone()
        };
        doc.set(&to, value)?;
        Ok(Flow::Continue)
    }
}

#[derive(Debug)]
struct DotExpander {
    field: String,
    path: Option<String>,
}

/// Parses `dot_expander`: `field` (with a dot, or `*`) and `path`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for a field without a dot.
pub fn dot_expander(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    if field != "*" && !field.contains('.') {
        return Err(config.error(Some("field"), "[field] field does not contain a dot"));
    }
    let path = config.opt_string("path")?;
    Ok(Box::new(DotExpander { field, path }))
}

impl Step for DotExpander {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let names: Vec<String> = {
            let map = match &self.path {
                Some(path) => match doc.get(path) {
                    Ok(Value::Object(map)) => map,
                    _ => return Ok(Flow::Continue),
                },
                None => doc.ctx(),
            };
            if self.field == "*" {
                map.keys()
                    .filter(|key| key.contains('.'))
                    .cloned()
                    .collect()
            } else if map.contains_key(&self.field) {
                vec![self.field.clone()]
            } else {
                Vec::new()
            }
        };
        let prefix = self.path.as_ref().map(|path| format!("{path}."));
        for name in names {
            let full = format!("{}{name}", prefix.as_deref().unwrap_or(""));
            if let Some((parent, _)) = full.rsplit_once('.')
                && doc.get(parent).is_ok_and(|value| !value.is_object())
            {
                let own_parent = name
                    .rsplit_once('.')
                    .map_or(name.as_str(), |(parent, _)| parent);
                return Err(IndexError::illegal_argument(format!(
                    "cannot expend [{name}], because [{own_parent}] is not an object field, but a value field"
                )));
            }
            let value = match &self.path {
                Some(path) => match doc.get(path).cloned() {
                    Ok(Value::Object(mut map)) => {
                        let value = map.remove(&name).unwrap_or(Value::Null);
                        doc.set(path, Value::Object(map))?;
                        value
                    }
                    _ => continue,
                },
                None => doc.ctx_mut().remove(&name).unwrap_or(Value::Null),
            };
            if doc.has(&full) {
                doc.append(&full, value, true)?;
            } else {
                doc.set(&full, value)?;
            }
        }
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
