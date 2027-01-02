//! What a request with the mappings of `semantic` fields becomes before it is read: each field gets its model, and the object
//! for what that model makes of it. OpenSearch does this for a new index, for new fields and for templates.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{INFO, INFO_NAME, MODEL, SELECTION, SEMANTIC, info, model::Model, params};
use crate::error::{ErrorKind, IndexError};

/// The cluster settings with the models that `model_selection` may find start with this.
pub const SETTINGS: &str = "plugins.neural_search.model_selection.model_id.";

/// The `semantic` fields of a request, by their paths.
#[derive(Debug, Default)]
pub struct Fields(BTreeMap<String, Field>);

#[derive(Debug)]
struct Field {
    config: Map<String, Value>,
    /// The `model_type` that its `model_selection` asks for.
    wanted: Option<String>,
}

impl Fields {
    /// Those in `mappings`, each with its model: `named` knows that of a cluster setting.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for fields without a model or with a wrong name for their object, all of them
    /// together, and for a `model_selection` that finds no model.
    pub fn of(
        mappings: &mut Value,
        named: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, IndexError> {
        let mut found = BTreeMap::new();
        if let Some(properties) = properties(mappings) {
            collect(properties, "", &mut found);
        }
        let is_chosen = |config: &Map<String, Value>| {
            config.get(SELECTION).is_some_and(|given| !given.is_null())
        };
        let wrong: Vec<String> = found
            .iter()
            .filter(|(_, config)| !is_chosen(config))
            .flat_map(|(path, config)| wrong(path, config))
            .collect();
        refused(&wrong)?;
        let mut fields = BTreeMap::new();
        for (path, mut config) in found {
            let wanted = if is_chosen(&config) {
                let wanted = choose(&path, &mut config, named)?;
                refused(&self::wrong(&path, &config))?;
                Some(wanted)
            } else {
                None
            };
            fields.insert(path, Field { config, wanted });
        }
        Ok(Self(fields))
    }

    /// The models that they need, each once.
    #[must_use]
    pub fn models(&self) -> Vec<String> {
        let mut models: Vec<String> = self.0.values().map(Field::model).collect();
        models.sort_unstable();
        models.dedup();
        models
    }

    /// Puts into `mappings` what the fields need, now that `models` are known.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a model that does not go with its field.
    pub fn complete(
        self,
        mappings: &mut Value,
        models: &BTreeMap<String, Model>,
    ) -> Result<(), IndexError> {
        let Some(properties) = properties(mappings) else {
            return Ok(());
        };
        for (path, field) in self.0 {
            let info = models
                .get(&field.model())
                .map(|model| field.info(&path, model))
                .transpose();
            let info = info.map_err(|why| {
                IndexError::illegal_argument(format!(
                    "Failed to transform the mapping for the semantic field at {path} due to {}",
                    why.reason
                ))
                .with_caused_by(why)
            })?;
            let (within, name) = enter(properties, &path);
            let object = match field.config.get(INFO_NAME).and_then(Value::as_str) {
                Some(given) => given.to_owned(),
                None => format!("{name}{INFO}"),
            };
            if let Some(info) = info {
                within.insert(object, info);
            }
            within.insert(name.to_owned(), field.config.into());
        }
        Ok(())
    }
}

impl Field {
    fn model(&self) -> String {
        let model = self.config.get(MODEL).and_then(Value::as_str);
        model.unwrap_or_default().to_owned()
    }

    fn info(&self, path: &str, model: &Model) -> Result<Value, IndexError> {
        if let Some(wanted) = &self.wanted {
            let kind = if model.is_dense()? { "DENSE" } else { "SPARSE" };
            if kind != wanted {
                return Err(IndexError::illegal_argument(format!(
                    "The model [{}] is a {kind} model, which does not match the requested model_type [{wanted}].",
                    model.id
                )));
            }
        }
        info::of(path, &self.config, model)
    }
}

/// OpenSearch's error for a model that is not there, or that cannot be read, for `why`.
#[must_use]
pub fn unknown_model(id: &str, why: &str) -> IndexError {
    let why = format!("Failed to fetch model [{id}]: {why}");
    IndexError::of(ErrorKind::RuntimeException, why)
}

fn properties(mappings: &mut Value) -> Option<&mut Map<String, Value>> {
    let root = if mappings.get("_doc").is_some_and(Value::is_object) {
        mappings.get_mut("_doc")?
    } else {
        mappings
    };
    root.get_mut("properties")?.as_object_mut()
}

/// Adds to `found` the `semantic` fields in `properties`, which are those of the object at `parent`.
fn collect(
    properties: &Map<String, Value>,
    parent: &str,
    found: &mut BTreeMap<String, Map<String, Value>>,
) {
    for (name, field) in properties {
        let Value::Object(field) = field else {
            continue;
        };
        let path = match parent {
            "" => name.clone(),
            parent => format!("{parent}.{name}"),
        };
        if field.get("type").and_then(Value::as_str) == Some(SEMANTIC) {
            found.insert(path.clone(), field.clone());
        }
        if let Some(Value::Object(inner)) = field.get("properties") {
            collect(inner, &path, found);
        }
    }
}

fn refused(wrong: &[String]) -> Result<(), IndexError> {
    if wrong.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(wrong.join("; ")))
}

/// What is wrong with `config`, that of the field at `path`.
fn wrong(path: &str, config: &Map<String, Value>) -> Vec<String> {
    let field = format!("for the semantic field at {path}");
    let model = match config.get(MODEL) {
        None | Some(Value::Null) => Some(format!("{MODEL} is required {field}")),
        Some(Value::String(model)) if !model.is_empty() => None,
        Some(_) => Some(format!("{MODEL} should be a non-empty string {field}")),
    };
    let name = config.get(INFO_NAME).and_then(|name| match name {
        Value::String(name) if name.is_empty() => {
            Some(format!("{INFO_NAME} cannot be an empty string {field}"))
        }
        Value::String(name) => name
            .contains('.')
            .then(|| format!("{INFO_NAME} should not contain '.' {field}")),
        _ => Some(format!("{INFO_NAME} should be a non-empty string {field}")),
    });
    model.into_iter().chain(name).collect()
}

/// Gives `config`, that of the field at `path`, the model that its `model_selection` finds; the type of model that it wants.
fn choose(
    path: &str,
    config: &mut Map<String, Value>,
    named: &dyn Fn(&str) -> Option<String>,
) -> Result<String, IndexError> {
    let selection = params::selection(config.get(SELECTION).unwrap_or(&Value::Null))?;
    let text = |name: &str| selection[name].as_str().unwrap_or_default().to_owned();
    let (language, kind) = (text("language_option"), text("model_type"));
    let setting = format!(
        "{SETTINGS}{}.{}",
        kind.to_lowercase(),
        language.to_lowercase()
    );
    let asked = format!("[language_option={language}, model_type={kind}]");
    let model = named(&setting).filter(|model| !model.is_empty());
    let model = model.ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "No model_id is configured for the model_selection {asked}. Deploy a {kind} model and set the cluster setting \
             [{setting}] to its model_id, then retry."
        ))
    })?;
    match config.get(MODEL) {
        None | Some(Value::Null) => {
            config.insert(MODEL.to_owned(), model.into());
        }
        Some(Value::String(given)) if *given == model => {}
        Some(Value::String(given)) => {
            return Err(IndexError::illegal_argument(format!(
                "The provided model_id [{given}] for the semantic field at {path} does not match the model_id [{model}] \
                 resolved from model_selection {asked}. Provide the matching model_id or omit it."
            )));
        }
        Some(_) => {
            return Err(IndexError::illegal_argument(format!(
                "The model_id for the semantic field at {path} must be a string."
            )));
        }
    }
    Ok(kind)
}

/// The object in `properties` that the field at `path` is in, and the field's name there. Fields whose names say with dots
/// that they are in an object come into it.
fn enter<'a, 'p>(
    mut properties: &'a mut Map<String, Value>,
    path: &'p str,
) -> (&'a mut Map<String, Value>, &'p str) {
    let mut rest = path;
    while let Some((parent, inner)) = rest.split_once('.') {
        rest = inner;
        if !properties.contains_key(parent) {
            let prefix = format!("{parent}.");
            let (within, others) = std::mem::take(properties)
                .into_iter()
                .partition::<Map<_, _>, _>(|(name, _)| name.starts_with(&prefix));
            *properties = others;
            let within = within
                .into_iter()
                .map(|(name, field)| (name[prefix.len()..].to_owned(), field));
            let within: Map<_, _> = within.collect();
            let object = Map::from_iter([("properties".to_owned(), within.into())]);
            properties.insert(parent.to_owned(), object.into());
        }
        let object = properties.entry(parent).or_insert(Value::Null);
        if !object.is_object() {
            *object = Map::new().into();
        }
        let inner = &mut object["properties"];
        if !inner.is_object() {
            *inner = Map::new().into();
        }
        let Value::Object(next) = inner else {
            unreachable!("it was made an object")
        };
        properties = next;
    }
    (properties, rest)
}
