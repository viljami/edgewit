//! PPL's functions of JSON texts (ADR 0415). A text that is no JSON gives `NULL`.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/functions/json/>

use serde_json::Value;

use super::{
    eval::{Bad, Context},
    signature::{Function, Gives},
    value::Val,
};
use crate::java_hash;

pub(crate) mod doc;
mod edit;
mod path;

use doc::Doc;
use path::Path;

const TEXT: &str = "{[STRING]}";
const REST: &str = "{[STRING,ANY...],[STRING]}";

pub const FUNCTIONS: &[Function] = &[
    Function::new(&["json"], TEXT, Gives::Text, |_, args| {
        let text = args[0].text();
        Ok(Doc::read(&text).map(|_| text).into())
    }),
    Function::new(&["json_valid"], TEXT, Gives::Boolean, |_, args| {
        Ok(Doc::read(&args[0].text()).is_some().into())
    }),
    Function::new(&["json_array"], "{[ANY...],[]}", Gives::Text, |_, args| {
        Ok(Doc::List(args.iter().map(Doc::of).collect())
            .to_string()
            .into())
    })
    .with_nulls(),
    Function::new(&["json_object"], "{[ANY...],[]}", Gives::Text, object).with_nulls(),
    Function::new(&["json_array_length"], TEXT, Gives::Integer, |_, args| {
        Ok(match Doc::whole(&args[0].text()) {
            Some(Doc::List(items)) => i64::try_from(items.len()).ok().into(),
            _ => Val::Null,
        })
    }),
    Function::new(&["json_keys"], TEXT, Gives::Text, |_, args| {
        Ok(match Doc::read(&args[0].text()) {
            Some(Doc::Map(fields)) => {
                let names = fields.into_iter().map(|(name, _)| Doc::Text(name));
                Doc::List(names.collect()).to_string().into()
            }
            _ => Val::Null,
        })
    }),
    Function::new(&["json_extract"], REST, Gives::Text, extract),
    Function::new(&["json_delete"], REST, Gives::Text, |_, args| {
        let mut doc = Doc::read(&args[0].text());
        for path in &args[1..] {
            let path = Path::read(&path.text())?;
            doc = doc.zip(path).map(|(doc, path)| edit::without(doc, &path));
        }
        Ok(shown(doc))
    }),
    Function::new(&["json_set"], REST, Gives::Text, |_, args| {
        changed("JSON_SET", args, |doc, path, value| {
            edit::set(doc, path, &Doc::of(value), value);
        })
    }),
    Function::new(&["json_append"], REST, Gives::Text, |_, args| {
        changed("JSON_APPEND", args, |doc, path, value| {
            edit::append(doc, path, &[Doc::of(value)]);
        })
    }),
    Function::new(&["json_extend"], REST, Gives::Text, |_, args| {
        changed("JSON_EXTEND", args, |doc, path, value| {
            let values = match (Doc::of(value), value) {
                (Doc::List(items), _) => items,
                (doc, Val::Text(text)) => match Doc::whole(text) {
                    Some(Doc::List(items)) => items.into_iter().map(Doc::with_fractions).collect(),
                    _ => vec![doc],
                },
                (doc, _) => vec![doc],
            };
            edit::append(doc, path, &values);
        })
    }),
];

fn shown(doc: Option<Doc>) -> Val {
    doc.map(|doc| doc.to_string()).into()
}

/// The document `args[0]` with each path of `args` and the value after it handed to `edit`.
fn changed(name: &str, args: &[Val], edit: fn(&mut Doc, &Path, &Val)) -> Result<Val, Bad> {
    let (pairs, []) = args[1..].as_chunks::<2>() else {
        return Err(unpaired(name));
    };
    let mut doc = Doc::read(&args[0].text());
    for [path, value] in pairs {
        let path = Path::read(&path.text())?;
        doc = doc.zip(path).map(|(mut doc, path)| {
            edit(&mut doc, &path, value);
            doc
        });
    }
    Ok(shown(doc))
}

fn unpaired(name: &str) -> Bad {
    Bad::evaluation(format!("{name} function expects a value for each name"))
}

/// An object of names and values, its fields in the order of a Java `HashMap`.
fn object(_: &Context, args: &[Val]) -> Result<Val, Bad> {
    let (pairs, []) = args.as_chunks::<2>() else {
        return Err(unpaired("JSON_OBJECT"));
    };
    let mut fields: Vec<(String, Doc)> = Vec::new();
    for [name, value] in pairs {
        let name = match name {
            Val::Text(name) => name,
            Val::Null => {
                return Err(Bad::of(
                    "CalciteException",
                    "Null key of JSON object is not allowed",
                ));
            }
            other => {
                let name = other.text();
                return Err(Bad::evaluation(format!(
                    "JSON_OBJECT function expects texts as names, but got [{name}]"
                )));
            }
        };
        let value = Doc::of(value);
        match fields.iter_mut().find(|(known, _)| known == name) {
            Some((_, known)) => *known = value,
            None => fields.push((name.clone(), value)),
        }
    }
    java_hash::in_map_order(&mut fields, |(name, _)| name);
    Ok(Doc::Map(fields).to_string().into())
}

/// What one path finds, a text as it is; of several paths a list.
fn extract(_: &Context, args: &[Val]) -> Result<Val, Bad> {
    let paths = &args[1..];
    let Some(doc) = Doc::read(&args[0].text()) else {
        return Ok(Val::Null);
    };
    let mut found = Vec::new();
    for path in paths {
        let path = Path::read(&path.text())?;
        found.push(path.and_then(|path| path.find(&doc)).unwrap_or(Doc::Null));
    }
    if found.len() > 1 {
        return Ok(Doc::List(found).to_string().into());
    }
    Ok(match found.pop() {
        None | Some(Doc::Null) => Val::Null,
        Some(Doc::Text(text)) => text.into(),
        Some(doc) => doc.to_string().into(),
    })
}

impl Doc {
    /// A value of a row.
    fn of(value: &Val) -> Self {
        match value {
            Val::Null => Self::Null,
            Val::Bool(value) => Self::Flag(*value),
            Val::Whole(whole) => Self::Number((*whole).into()),
            Val::Real(real) => serde_json::Number::from_f64(*real).map_or(Self::Null, Self::Number),
            Val::Other(value) => Self::from(value),
            value => Self::Text(value.text()),
        }
    }
}

impl From<&Value> for Doc {
    fn from(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Flag(*value),
            Value::Number(number) => Self::Number(number.clone()),
            Value::String(text) => Self::Text(text.clone()),
            Value::Array(items) => Self::List(items.iter().map(Self::from).collect()),
            Value::Object(map) => {
                let fields = map.iter().map(|(name, value)| (name.clone(), value.into()));
                Self::Map(fields.collect())
            }
        }
    }
}

#[cfg(test)]
mod tests;
