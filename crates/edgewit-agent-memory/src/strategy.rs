//! Which facts a model is to find in what was said, and for whom.

use edgewit_ml::{
    Refusal,
    fields::{Fields, flag, object, text, written},
};
use serde_json::{Value, json};

use crate::{
    NAMESPACE, Words,
    read::{map, words},
};

/// What kind of facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Semantic,
    Preference,
    Summary,
}

impl Sort {
    const ALL: [Self; 3] = [Self::Semantic, Self::Preference, Self::Summary];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Semantic => "SEMANTIC",
            Self::Preference => "USER_PREFERENCE",
            Self::Summary => "SUMMARY",
        }
    }

    fn parse(name: &str) -> Result<Self, Refusal> {
        let mut all = Self::ALL.into_iter();
        let found = all.find(|sort| sort.name().eq_ignore_ascii_case(name));
        found.ok_or_else(|| {
            Refusal::bad(format!(
                "Invalid memory type: {name}. Must be SEMANTIC, USER_PREFERENCE, or SUMMARY"
            ))
        })
    }
}

/// A strategy, or the parts of it that a change names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strategy {
    pub id: Option<String>,
    pub enabled: Option<bool>,
    pub sort: Option<Sort>,
    /// The names in a namespace that a fact belongs to.
    pub namespace: Option<Vec<String>>,
    pub config: Option<Fields>,
}

impl Strategy {
    pub(crate) fn read(value: &Value) -> Result<Self, Refusal> {
        let fields = object(value, "strategies")?;
        let sort = text(fields, "type")?.map(|name| Sort::parse(&name));
        Ok(Self {
            id: text(fields, "id")?.filter(|id| !id.trim().is_empty()),
            enabled: flag(fields, "enabled")?,
            sort: sort.transpose()?,
            namespace: words(fields, NAMESPACE)?,
            config: map(fields, "configuration")?,
        })
    }

    pub(crate) fn show(&self) -> Value {
        let mut shown = json!({"id": self.id, "enabled": self.enabled});
        if let Some(sort) = self.sort {
            shown["type"] = sort.name().into();
        }
        if let Some(namespace) = &self.namespace {
            shown[NAMESPACE] = json!(namespace);
        }
        if let Some(config) = self.config.as_ref().filter(|config| !config.is_empty()) {
            shown["configuration"] = config.clone().into();
        }
        shown
    }

    pub(crate) fn check(&self) -> Result<(), Refusal> {
        if self.namespace.as_ref().is_none_or(Vec::is_empty) {
            return Err(Refusal::bad(
                "Strategy namespace is required. Please provide a non-empty namespace array.",
            ));
        }
        self.sort
            .map(|_| ())
            .ok_or_else(|| Refusal::bad("Strategy type is required."))
    }

    /// Gives a new strategy what it did not say: its id, which ends in `random`, and that it is on.
    pub(crate) fn complete(&mut self, random: &str) {
        let sort = self.sort.map(Sort::name).unwrap_or_default();
        let id = || format!("{}_{random}", sort.to_lowercase());
        self.id.get_or_insert_with(id);
        self.enabled.get_or_insert(true);
    }

    #[must_use]
    pub fn is_on(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    /// The option `name` of its configuration, as text; none if it is blank.
    pub(crate) fn option(&self, name: &str) -> Option<String> {
        let value = self.config.as_ref()?.get(name)?;
        let text = Some(value).filter(|value| !value.is_null()).map(written);
        text.filter(|text| !text.trim().is_empty())
    }

    /// The part of the namespace `given` that its facts belong to; `None` if something is missing there.
    #[must_use]
    pub fn space(&self, given: &Words) -> Option<Words> {
        let names = self.namespace.as_deref().unwrap_or_default().iter();
        let part = names.map(|name| Some((name.clone(), given.get(name)?.clone())));
        part.collect()
    }
}

/// Changes the strategies `kept`: one of `changes` with an id changes that one, any other is new. `random` makes the ends of
/// new ids.
pub(crate) fn merge(
    kept: &mut Vec<Strategy>,
    changes: Vec<Strategy>,
    random: &dyn Fn() -> String,
) -> Result<(), Refusal> {
    for mut change in changes {
        let Some(id) = change.id.clone() else {
            change.check()?;
            change.complete(&random());
            kept.push(change);
            continue;
        };
        let found = kept.iter_mut().find(|kept| kept.id.as_ref() == Some(&id));
        let found = found
            .ok_or_else(|| Refusal::status(404, format!("Strategy with id {id} not found")))?;
        if let (Some(new), Some(old)) = (change.sort, found.sort)
            && new != old
        {
            return Err(Refusal::bad(format!(
                "Cannot change strategy type from {} to {} for strategy {id}",
                old.name(),
                new.name()
            )));
        }
        found.enabled = change.enabled.or(found.enabled);
        found.namespace = change.namespace.or_else(|| found.namespace.take());
        found.config = change.config.or_else(|| found.config.take());
        found.check()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
