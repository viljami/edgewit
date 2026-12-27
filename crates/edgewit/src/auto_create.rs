//! Creating the index a write names when it does not exist, as `action.auto_create_index` allows (ADR 0124).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use std::sync::Arc;

use axum::extract::FromRef;
use edgewit_core::{
    catalog::glob_matches,
    engine::Engine,
    error::{ErrorKind, IndexError},
};

use crate::{cluster_settings::Store, state::AppState};

/// The cluster setting: `true`, `false`, or a comma list of patterns, each allowed (`+` or no sign) or not (`-`).
pub(crate) const SETTING: &str = "action.auto_create_index";

/// What the setting says about one name.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Allowed,
    Off,
    /// A list refuses the name, and why.
    Refused(String),
}

/// Creates missing indices for the write handlers.
#[derive(Debug, Clone)]
pub struct AutoCreate {
    settings: Arc<Store>,
    /// In a cluster the coordinating node creates the index on the cluster manager before the write runs
    /// ([`crate::cluster::route`]); the handler only says why there is none.
    clustered: bool,
}

impl FromRef<AppState> for AutoCreate {
    fn from_ref(state: &AppState) -> Self {
        Self {
            settings: Arc::clone(&state.node.settings),
            clustered: state.cluster.is_some(),
        }
    }
}

impl AutoCreate {
    /// That of the coordinating node of a cluster, with the node's `settings`.
    pub(crate) fn coordinating(settings: &Arc<Store>) -> Self {
        Self {
            settings: Arc::clone(settings),
            clustered: true,
        }
    }

    /// Creates index `name`, with its matching template, when neither an index nor an alias has the name and the
    /// setting allows it. A setting of `false` creates nothing and is no error here: the write then finds no index.
    ///
    /// # Errors
    ///
    /// OpenSearch's `index_not_found_exception` when a pattern refuses the name, and the errors of a create request.
    pub(crate) fn ensure(&self, engine: &Engine, name: &str) -> Result<(), IndexError> {
        if !engine.is_recovered() || !is_missing(engine, name) {
            return Ok(());
        }
        match verdict(self.settings.get(SETTING).as_deref(), name) {
            Verdict::Off => Ok(()),
            Verdict::Refused(why) => Err(refused(name, &why)),
            Verdict::Allowed => {
                edgewit_core::name::validate(name).map_err(|invalid| IndexError {
                    index_uuid: Some("_na_".to_owned()),
                    ..invalid
                })?;
                let index = unless_there(engine.new_for_write(name, b"{}"))?;
                let index = index.filter(|_| !self.clustered);
                let created = index.map(|index| unless_there(engine.create_index(&index)));
                created.transpose().map(|_| ())
            }
        }
    }

    /// [`AutoCreate::ensure`] for `_update`, which says so when the setting is `false`, and creates no data stream.
    ///
    /// # Errors
    ///
    /// Those of [`AutoCreate::ensure`].
    pub(crate) fn ensure_for_update(&self, engine: &Engine, name: &str) -> Result<(), IndexError> {
        if engine.is_recovered() && wanted(engine, &self.settings, name) {
            unless_there(engine.new_index(name, b"{}"))?;
        }
        self.ensure(engine, name)?;
        if engine.is_recovered()
            && is_missing(engine, name)
            && verdict(self.settings.get(SETTING).as_deref(), name) == Verdict::Off
        {
            return Err(refused(name, "is [false]"));
        }
        Ok(())
    }
}

/// What was `made`; nothing when another write made it first, after this one saw that it was missing.
fn unless_there<T>(made: Result<T, IndexError>) -> Result<Option<T>, IndexError> {
    match made {
        Err(error) if error.kind == ErrorKind::ResourceAlreadyExistsException => Ok(None),
        made => made.map(Some),
    }
}

/// Whether a write to `name` asks for a new index: `name` is missing, and `settings` allow it.
pub(crate) fn wanted(engine: &Engine, settings: &Store, name: &str) -> bool {
    is_missing(engine, name) && verdict(settings.get(SETTING).as_deref(), name) == Verdict::Allowed
}

fn is_missing(engine: &Engine, name: &str) -> bool {
    engine
        .catalog()
        .write_index(name)
        .is_err_and(|error| error.kind == ErrorKind::IndexNotFoundException)
}

fn refused(name: &str, why: &str) -> IndexError {
    let missing = IndexError::not_found(name);
    IndexError {
        reason: format!("{} and [{SETTING}] {why}", missing.reason),
        resource_type: None,
        ..missing
    }
}

/// The patterns of a list, each with whether it allows the names it matches.
fn patterns(list: &str) -> impl Iterator<Item = (&str, bool)> {
    list.split(',').map(|part| {
        let part = part.trim();
        match part.strip_prefix('-') {
            Some(pattern) => (pattern, false),
            None => (part.strip_prefix('+').unwrap_or(part), true),
        }
    })
}

/// The first pattern of the list that matches `name` decides.
fn verdict(setting: Option<&str>, name: &str) -> Verdict {
    let list = match setting {
        None | Some("" | "true") => return Verdict::Allowed,
        Some("false") => return Verdict::Off,
        Some(list) => list,
    };
    match patterns(list).find(|(pattern, _)| glob_matches(pattern, name)) {
        Some((_, true)) => Verdict::Allowed,
        Some((pattern, false)) => Verdict::Refused(format!(
            "contains [-{pattern}] which forbids automatic creation of the index"
        )),
        None => Verdict::Refused(format!("([{list}]) doesn't match")),
    }
}

/// Checks a value of the setting.
///
/// # Errors
///
/// OpenSearch's words for a list with an empty part, or a sign without a pattern.
pub(crate) fn check(value: &str) -> Result<(), String> {
    if matches!(value, "" | "true" | "false") {
        return Ok(());
    }
    for part in value.split(',').map(str::trim) {
        let why = match part {
            "" => "must be either [true, false, or a comma separated list of index patterns]"
                .to_owned(),
            "+" | "-" => format!("must contain an index name after [{part}]"),
            _ => continue,
        };
        return Err(format!(
            "Can't parse [{value}] for setting [{SETTING}] {why}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
