//! Synonyms sets (ADR 0161): lists of synonym rules with a name, which the search analyzers of any index can use and
//! which change without closing an index. Kept in `<data_dir>/synonyms.json`, which a cluster publishes and a snapshot
//! holds with the other metadata files.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    analysis::{filter::rule, params::Params},
    atomic_file,
    error::{ErrorKind, IndexError},
};

/// Where the sets are kept, under `data_dir`.
pub const FILE: &str = "synonyms.json";

/// The setting of a filter that names a set.
pub const PARAM: &str = "synonyms_set";

/// How many rules a set can have.
pub const MAX_RULES: usize = 10_000;

/// The longest name of a set or a rule, in bytes.
pub const MAX_NAME_BYTES: usize = 255;

/// One rule, such as `laptop, notebook` or `tv => television`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub synonyms: String,
}

impl Rule {
    /// The rule `id`, without the white space around `synonyms`.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a bad id, or for what is not one rule.
    pub fn new(id: &str, synonyms: &str) -> Result<Self, IndexError> {
        check_name("a synonym rule's id", id)?;
        let synonyms = synonyms.trim();
        rule::check(synonyms).map_err(|why| {
            IndexError::illegal_argument(format!("[{synonyms}] of the rule [{id}] {why}"))
        })?;
        Ok(Self {
            id: id.to_owned(),
            synonyms: synonyms.to_owned(),
        })
    }
}

/// The sets by name, each with its rules in the order they were given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sets(BTreeMap<String, Vec<Rule>>);

impl Sets {
    /// Those in `data_dir`; none when it has no file.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn load(data_dir: &Path) -> io::Result<Self> {
        match atomic_file::read(&data_dir.join(FILE)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }

    /// Replaces the file in `data_dir`.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        atomic_file::write(data_dir, FILE, &serde_json::to_vec(self)?)
    }

    /// Every set, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[Rule])> {
        self.0
            .iter()
            .map(|(name, rules)| (name.as_str(), rules.as_slice()))
    }

    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// The rules of the set `name`.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` without such a set.
    pub fn get(&self, name: &str) -> Result<&[Rule], IndexError> {
        self.0
            .get(name)
            .map(Vec::as_slice)
            .ok_or_else(|| missing(name))
    }

    /// The rule `id` of the set `name`.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` without such a set or rule.
    pub fn rule(&self, name: &str, id: &str) -> Result<&Rule, IndexError> {
        let mut rules = self.get(name)?.iter();
        rules
            .find(|rule| rule.id == id)
            .ok_or_else(|| missing_rule(name, id))
    }

    /// Gives the set `name` these rules, and says whether it is new.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a bad name, an id that two rules have, or more than [`MAX_RULES`].
    pub fn put(&mut self, name: &str, rules: Vec<Rule>) -> Result<bool, IndexError> {
        check_name("a synonyms set's name", name)?;
        check_count(name, rules.len())?;
        let mut ids = BTreeSet::new();
        if let Some(twice) = rules.iter().find(|rule| !ids.insert(&rule.id)) {
            return Err(IndexError::illegal_argument(format!(
                "the synonyms set [{name}] has the rule [{}] more than once",
                twice.id
            )));
        }
        Ok(self.0.insert(name.to_owned(), rules).is_none())
    }

    /// Puts `rule` in the place of the one with its id in the set `name`, or at the end, and says whether it is new.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` without such a set, `illegal_argument_exception` for one that is full.
    pub fn put_rule(&mut self, name: &str, rule: Rule) -> Result<bool, IndexError> {
        let rules = self.rules_mut(name)?;
        if let Some(old) = rules.iter_mut().find(|old| old.id == rule.id) {
            *old = rule;
            return Ok(false);
        }
        check_count(name, rules.len() + 1)?;
        rules.push(rule);
        Ok(true)
    }

    /// Takes the rule `id` out of the set `name`.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` without such a set or rule.
    pub fn delete_rule(&mut self, name: &str, id: &str) -> Result<(), IndexError> {
        let rules = self.rules_mut(name)?;
        let at = rules
            .iter()
            .position(|rule| rule.id == id)
            .ok_or_else(|| missing_rule(name, id))?;
        rules.remove(at);
        Ok(())
    }

    /// # Errors
    ///
    /// 404 `resource_not_found_exception` without the set `name`.
    pub fn delete(&mut self, name: &str) -> Result<(), IndexError> {
        self.0.remove(name).map(|_| ()).ok_or_else(|| missing(name))
    }

    fn rules_mut(&mut self, name: &str) -> Result<&mut Vec<Rule>, IndexError> {
        self.0.get_mut(name).ok_or_else(|| missing(name))
    }
}

/// Puts the rules of the set that a filter's `params` name in the place of its name. A set that is not among `sets` has
/// none.
///
/// # Errors
///
/// `illegal_argument_exception` for a filter with rules of its own too, or that says it is for indexing.
pub fn fill(sets: Option<&Sets>, params: &mut Params) -> Result<(), IndexError> {
    let Some(name) = params.string(PARAM) else {
        return Ok(());
    };
    if let Some(own) = ["synonyms", "synonyms_path"]
        .iter()
        .find(|own| params.has(own))
    {
        return Err(IndexError::illegal_argument(format!(
            "a synonym filter has either [{own}] or [{PARAM}], not both"
        )));
    }
    if !params.flag("updateable", true)? {
        return Err(IndexError::illegal_argument(format!(
            "[updateable] of a filter with [{PARAM}] cannot be [false]: the rules can change at any time"
        )));
    }
    let rules = sets.and_then(|sets| sets.0.get(&name));
    let rules = rules.into_iter().flatten();
    params.insert("updateable", true.into());
    params.insert(
        "synonyms",
        rules
            .map(|rule| Value::from(rule.synonyms.as_str()))
            .collect(),
    );
    params.remove(PARAM);
    Ok(())
}

fn check_name(what: &str, name: &str) -> Result<(), IndexError> {
    let why = if name.trim().is_empty() {
        "must not be empty".to_owned()
    } else if name.len() > MAX_NAME_BYTES {
        format!(
            "must not be longer than {MAX_NAME_BYTES} bytes, got {}",
            name.len()
        )
    } else {
        return Ok(());
    };
    Err(IndexError::illegal_argument(format!("{what} {why}")))
}

fn check_count(name: &str, count: usize) -> Result<(), IndexError> {
    if count > MAX_RULES {
        return Err(IndexError::illegal_argument(format!(
            "the synonyms set [{name}] can have at most {MAX_RULES} rules, got {count}"
        )));
    }
    Ok(())
}

fn missing(name: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ResourceNotFoundException,
        format!("synonyms set [{name}] not found"),
    )
}

fn missing_rule(name: &str, id: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ResourceNotFoundException,
        format!("synonym rule [{id}] not found in the synonyms set [{name}]"),
    )
}

#[cfg(test)]
mod tests;
