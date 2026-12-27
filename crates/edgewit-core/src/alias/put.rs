//! One alias put by itself: `PUT /{index}/_alias/{name}` and its other forms, whose body may name the indices and the
//! alias too. Read token by token, as OpenSearch does: the names in the body go before those in the path, of a list the
//! last value counts, and `null` is passed over.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/alias/>

use serde_json::Value;

use super::{Action, Alias, validate_name};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Kind, Node},
    search::given,
};

/// What a request has said so far.
#[derive(Debug, Default)]
struct Put {
    indices: String,
    alias: String,
    settings: Vec<(&'static str, Value)>,
}

/// The action of a request with `index` and `name` in its path, if any, and with `body`.
///
/// # Errors
///
/// `illegal_argument_exception` for an unknown field, and without an index or an alias; `json_parse_exception` for a body
/// that is no JSON; `invalid_alias_name_exception`, and those of a filter that is not a query.
pub fn read(index: Option<&str>, name: Option<&str>, body: &[u8]) -> Result<Action, IndexError> {
    let mut put = Put {
        indices: index.unwrap_or_default().to_owned(),
        alias: name.unwrap_or_default().to_owned(),
        settings: Vec::new(),
    };
    if !body.is_empty() {
        put.take_body(body)?;
    }
    put.build()
}

impl Put {
    fn take_body(&mut self, body: &[u8]) -> Result<(), IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::illegal_argument("No index alias is specified"));
        }
        let not_json = |why: String| {
            let why = format!("failed to parse the request body: {why}");
            IndexError::of(ErrorKind::JsonParseException, why)
        };
        let text = str::from_utf8(body).map_err(|err| not_json(err.to_string()))?;
        let body = json_tree::parse(text).map_err(not_json)?;
        match &body.kind {
            Kind::Object(fields) => fields
                .iter()
                .try_for_each(|field| self.take(&field.name, &field.value)),
            Kind::Array(items) => items.iter().try_for_each(|item| self.take("null", item)),
            _ => Ok(()),
        }
    }

    /// Takes `value`, which the field `name` has, or a list in it.
    fn take(&mut self, name: &str, value: &Node) -> Result<(), IndexError> {
        let unknown = || IndexError::illegal_argument(format!("unknown field [{name}]"));
        let is_object = matches!(value.kind, Kind::Object(_));
        match &value.kind {
            Kind::Null => return Ok(()),
            Kind::Array(items) => return items.iter().try_for_each(|item| self.take(name, item)),
            _ if is_object != (name == "filter") => return Err(unknown()),
            _ => {}
        }
        let (key, value) = match name {
            "index" => {
                self.indices = value.as_text();
                return Ok(());
            }
            "alias" => {
                self.alias = value.as_text();
                return Ok(());
            }
            "filter" => ("filter", value.to_value()),
            "routing" => ("routing", value.as_text().into()),
            "indexRouting" | "index-routing" | "index_routing" => {
                ("index_routing", value.as_text().into())
            }
            "searchRouting" | "search-routing" | "search_routing" => {
                ("search_routing", value.as_text().into())
            }
            "is_write_index" => ("is_write_index", given::flag(value)?.into()),
            "is_hidden" => ("is_hidden", given::flag(value)?.into()),
            _ => return Err(unknown()),
        };
        self.settings.retain(|(known, _)| *known != key);
        self.settings.push((key, value));
        Ok(())
    }

    fn build(self) -> Result<Action, IndexError> {
        let illegal = |why| Err(IndexError::illegal_argument(why));
        // Java's `split` drops what is empty at the end.
        let named = self.indices.trim_end_matches(',');
        if named.is_empty() {
            return illegal("[indices] can't be empty");
        }
        let indices: Vec<String> = named.split(',').map(str::to_owned).collect();
        if indices.iter().any(String::is_empty) {
            return illegal("[indices] can't contain empty string");
        }
        if self.alias.is_empty() {
            return illegal("[alias] can't be empty string");
        }
        validate_name(&self.alias)?;
        let mut alias = Alias::default();
        for (key, value) in &self.settings {
            // An empty filter is none.
            if value.as_object().is_none_or(|filter| !filter.is_empty()) {
                alias.set(&self.alias, key, value)?;
            }
        }
        Ok(Action::Add {
            indices,
            aliases: vec![self.alias],
            alias,
        })
    }
}

#[cfg(test)]
mod tests;
