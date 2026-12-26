//! The actions `alias` and `allocation` of a policy (ADR 0305): what they hold, and what they do to the managed index.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::action::Allocation;
use crate::{
    alias::{
        Alias,
        actions::Action,
        entry::{Entry, Verb},
        validate_name,
    },
    engine::Engine,
    error::IndexError,
};

/// One change of the managed index's aliases.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AliasChange {
    /// Whether the aliases are added; they are removed otherwise.
    pub adds: bool,
    pub aliases: Vec<String>,
    /// The settings of the aliases to add, as they were given.
    pub settings: Map<String, Value>,
    pub must_exist: Option<bool>,
}

impl AliasChange {
    pub(super) fn of(entry: Entry) -> Result<Self, IndexError> {
        if entry.verb == Verb::RemoveIndex {
            return Err(IndexError::illegal_argument(
                "Only ADD and REMOVE actions are allowed.",
            ));
        }
        if !entry.indices.is_empty() {
            return Err(IndexError::illegal_argument(
                "Alias action can only work on its applied index so don't accept index/indices parameter.",
            ));
        }
        if entry.aliases.is_empty() {
            return Err(IndexError::illegal_argument(
                "At least one alias needs to be specified.",
            ));
        }
        // What Edgewit cannot do shows at once; a name or a filter only when the action runs, as in the plugin.
        let hidden = entry.settings.iter().filter(|(key, _)| key == "is_hidden");
        Alias::of(&entry.aliases, &hidden.cloned().collect::<Vec<_>>())?;
        Ok(Self {
            adds: entry.verb == Verb::Add,
            aliases: entry.aliases,
            settings: entry.settings.into_iter().collect(),
            must_exist: entry.must_exist,
        })
    }

    pub(super) fn render(&self) -> Value {
        let mut body = self.settings.clone();
        body.insert("aliases".to_owned(), json!(self.aliases));
        if let Some(must_exist) = self.must_exist {
            body.insert("must_exist".to_owned(), json!(must_exist));
        }
        json!({self.verb(): body})
    }

    fn verb(&self) -> &'static str {
        if self.adds { "add" } else { "remove" }
    }

    /// The change on `index`, as `POST /_aliases` does it.
    fn on(&self, index: &str) -> Result<Action, IndexError> {
        let (indices, aliases) = (vec![index.to_owned()], self.aliases.clone());
        if !self.adds {
            return Ok(Action::Remove {
                indices,
                aliases,
                must_exist: self.must_exist,
            });
        }
        for name in &aliases {
            validate_name(name)?;
        }
        let settings: Vec<_> = self.settings.clone().into_iter().collect();
        Ok(Action::Add {
            alias: Alias::of(&aliases, &settings)?,
            indices,
            aliases,
        })
    }

    /// The change on `index` as OpenSearch writes it in the message of a failure.
    fn told(&self, index: &str) -> String {
        let shown = |key: &str| match self.settings.get(key) {
            None => "null".to_owned(),
            Some(Value::String(text)) => text.clone(),
            Some(value) => value.to_string(),
        };
        let specific = |key: &str| match self.settings.get(key) {
            None => shown("routing"),
            Some(_) => shown(key),
        };
        let must_exist = self.must_exist;
        format!(
            "AliasActions[type={},indices=[{index}],aliases=[{}],filter={},routing={},indexRouting={},searchRouting={},\
             writeIndex={},mustExist={}]",
            self.verb().to_ascii_uppercase(),
            self.aliases.join(", "),
            shown("filter"),
            shown("routing"),
            specific("index_routing"),
            specific("search_routing"),
            shown("is_write_index"),
            must_exist.map_or_else(|| "null".to_owned(), |must| must.to_string()),
        )
    }
}

/// Changes the aliases of `index`, all of them or none.
pub(super) fn change(
    engine: &Engine,
    index: &str,
    changes: &[AliasChange],
) -> Result<(), IndexError> {
    let actions = changes.iter().map(|change| change.on(index));
    engine.update_aliases(&actions.collect::<Result<Vec<_>, _>>()?)
}

/// What the action says when the aliases of `index` could not be changed.
pub(super) fn failed(index: &str, changes: &[AliasChange]) -> String {
    let told: Vec<String> = changes.iter().map(|change| change.told(index)).collect();
    format!(
        "Failed to update alias [index={index}] for actions: [actions=[{}]]",
        told.join(", ")
    )
}

/// The settings of the index that place its shards as `allocation` says.
pub(super) fn placement(allocation: &Allocation) -> Value {
    let groups = [
        ("require", &allocation.require),
        ("include", &allocation.include),
        ("exclude", &allocation.exclude),
    ];
    let mut settings = Map::new();
    for (group, attributes) in groups {
        for (attribute, value) in attributes {
            let key = format!("index.routing.allocation.{group}.{attribute}");
            settings.insert(key, json!(value));
        }
    }
    Value::Object(settings)
}
