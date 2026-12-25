//! The Hunspell dictionaries of this node: folders with an `.aff` file and `.dic` files, which someone puts there, as in
//! OpenSearch's `config` folder.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, RwLock},
};

use edgewit_hunspell::Dictionary;

use super::params::Params;
use crate::error::{ErrorKind, IndexError};

/// The folder in the data directory that has the files for analyzers, unless `path.analysis` says another.
pub const DIR: &str = "analysis";

/// The folder of the dictionaries in it.
const HUNSPELL: &str = "hunspell";

static FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

/// The dictionaries that were read, by folder. A file that changes is read again after a restart.
static READ: RwLock<BTreeMap<PathBuf, Arc<Dictionary>>> = RwLock::new(BTreeMap::new());

/// Held while a dictionary is read: one that several shards or requests need at once is read once.
static READING: Mutex<()> = Mutex::new(());

/// Reads dictionaries below `folder` from now on.
pub fn read_from(folder: &Path) {
    let mut place = FOLDER.write().unwrap_or_else(PoisonError::into_inner);
    *place = Some(folder.to_owned());
}

/// Which dictionary a filter has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// `ref_path`: a folder that has a `hunspell` folder of its own.
    group: Option<String>,
    locale: String,
}

impl Source {
    /// The dictionary that `params` name.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` without a name, and for one that could lead out of the folder.
    pub fn define(params: &Params) -> Result<Self, IndexError> {
        let names = ["locale", "language", "lang"];
        let locale = names.iter().find_map(|name| params.string(name));
        let group = params.string("ref_path");
        let locale = locale.ok_or_else(|| {
            IndexError::illegal_argument(if group.is_some() {
                "When using ref_path, the 'locale' parameter is required for hunspell token filter"
            } else {
                "The 'locale' parameter is required for hunspell token filter. Set it to the hunspell dictionary \
                 locale (e.g., 'en_US')."
            })
        })?;
        if let Some(group) = &group {
            check(
                "ref_path",
                group,
                "hyphens, underscores, and forward slashes",
                |c| matches!(c, '-' | '_' | '/'),
            )?;
        }
        check("locale", &locale, "hyphens, and underscores", |c| {
            matches!(c, '-' | '_')
        })?;
        Ok(Self { group, locale })
    }

    /// The dictionary, from its files the first time.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_state_exception` when it cannot be read, with the reason as its cause.
    pub fn read(&self) -> Result<Arc<Dictionary>, IndexError> {
        let folder = self.folder();
        let read = READ.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(dictionary) = read.get(&folder) {
            return Ok(Arc::clone(dictionary));
        }
        drop(read);
        let _reading = READING.lock().unwrap_or_else(PoisonError::into_inner);
        let read = READ.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(dictionary) = read.get(&folder) {
            return Ok(Arc::clone(dictionary));
        }
        drop(read);
        let dictionary = Arc::new(load(&folder).map_err(|reason| self.not_loaded(reason))?);
        let mut read = READ.write().unwrap_or_else(PoisonError::into_inner);
        read.insert(folder, Arc::clone(&dictionary));
        Ok(dictionary)
    }

    fn folder(&self) -> PathBuf {
        let place = FOLDER.read().unwrap_or_else(PoisonError::into_inner);
        let mut folder = place.clone().unwrap_or_else(|| PathBuf::from(DIR));
        folder.extend(&self.group);
        folder.join(HUNSPELL).join(&self.locale)
    }

    fn not_loaded(&self, reason: String) -> IndexError {
        let locale = &self.locale;
        let which = match &self.group {
            Some(group) => format!("ref_path [{group}] locale [{locale}]"),
            None => format!("locale: {locale}"),
        };
        IndexError::of(
            ErrorKind::IllegalStateException,
            format!("Failed to load hunspell dictionary for {which}"),
        )
        .with_caused_by(IndexError::of(ErrorKind::Exception, reason))
    }
}

/// Refuses a `value` with other characters than letters, digits and those that `also` has, which cannot be at an end.
fn check(
    name: &str,
    value: &str,
    others: &str,
    also: impl Fn(char) -> bool,
) -> Result<(), IndexError> {
    if value.is_empty() {
        return Err(IndexError::illegal_argument(format!(
            "Invalid {name}: value cannot be null or empty."
        )));
    }
    let is_plain = |c: char| c.is_ascii_alphanumeric();
    let ends = value.starts_with(is_plain) && value.ends_with(is_plain);
    if ends && value.chars().all(|c| is_plain(c) || also(c)) {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "Invalid {name}: [{value}]. Only alphanumeric characters, {others} are allowed."
    )))
}

/// The dictionary in `folder`, or what is wrong there.
fn load(folder: &Path) -> Result<Dictionary, String> {
    let shown = folder.display();
    let failed = |error: io::Error| format!("{shown}: {error}");
    let mut affixes = Vec::new();
    let mut words = Vec::new();
    for entry in fs::read_dir(folder).map_err(failed)? {
        let path = entry.map_err(failed)?.path();
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("aff") => affixes.push(path),
            Some("dic") => words.push(path),
            _ => {}
        }
    }
    let [affixes] = affixes.as_slice() else {
        return Err(format!(
            "{shown} must have one .aff file, but has {}",
            affixes.len()
        ));
    };
    words.sort();
    let affixes = fs::read(affixes).map_err(failed)?;
    let words: io::Result<Vec<_>> = words.iter().map(fs::read).collect();
    let words = words.map_err(failed)?;
    Dictionary::read(&affixes, &words, ignores_case(folder)?)
        .map_err(|error| format!("{shown}: {error}"))
}

/// `ignore_case` in the `settings.yml` or else the `settings.json` of `folder`, the one setting that a dictionary has.
fn ignores_case(folder: &Path) -> Result<bool, String> {
    let value = if let Ok(text) = fs::read_to_string(folder.join("settings.yml")) {
        text.lines()
            .find_map(|line| line.trim_start().strip_prefix("ignore_case:"))
            .map(|value| {
                let value = value.split(" #").next().unwrap_or(value);
                value.trim().trim_matches(['"', '\'']).to_owned()
            })
    } else if let Ok(text) = fs::read(folder.join("settings.json")) {
        let settings: serde_json::Value = serde_json::from_slice(&text)
            .map_err(|error| format!("{}: settings.json: {error}", folder.display()))?;
        settings.get("ignore_case").map(super::params::text)
    } else {
        None
    };
    match value.as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(other) => Err(format!(
            "{}: ignore_case must be true or false, not [{other}]",
            folder.display()
        )),
    }
}

#[cfg(test)]
pub mod tests;
