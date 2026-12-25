//! What an index gets from the templates, without making one: `POST /_index_template/_simulate_index/{index}` and
//! `/_simulate[/{template}]` (ADR 0256).
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>

use serde_json::{Value, json};

use super::{IndexTemplate, Templates, best, body, clash, legacy::LegacyTemplates};
use crate::error::IndexError;

/// The index that a template on its own is shown for. OpenSearch adds a random end.
const INDEX: &str = "simulate_template_index";

/// Which template to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// The one that an index of this name gets, with the named template among the others, if one is given.
    Index(String, Option<(String, IndexTemplate)>),
    /// A stored one.
    Stored(String),
    /// The named one, in the place of a stored one of that name.
    Given(String, IndexTemplate),
}

/// The settings, mappings and aliases that `asked` gives, and the names and patterns of the other templates that some index
/// matches too. `None` when no template matches the index.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a template that is not stored, or whose patterns and priority another one
/// has; `i_o_exception`.
pub fn simulate(
    asked: Asked,
    templates: &Templates,
    components: &Templates,
    legacy: &LegacyTemplates,
) -> Result<Option<Value>, IndexError> {
    let mut all = templates.get(None)?.into_iter().collect();
    let mut add = |name: &str, template: IndexTemplate| {
        clash(&all, name, &template)?;
        all.insert(name.to_owned(), template);
        Ok::<_, IndexError>(())
    };
    let (index, wanted) = match asked {
        Asked::Index(index, given) => {
            if let Some((name, template)) = given {
                add(&name, template)?;
            }
            (index, None)
        }
        Asked::Stored(name) => (INDEX.to_owned(), Some(name)),
        Asked::Given(name, template) => {
            add(&name, template)?;
            (INDEX.to_owned(), Some(name))
        }
    };
    let found = match &wanted {
        None => best(&all, &index, false),
        Some(name) => Some(all.get_key_value(name).ok_or_else(|| {
            let reason = format!("unable to simulate template [{name}] that does not exist");
            IndexError::illegal_argument(reason)
        })?),
    };
    let Some((name, template)) = found else {
        return Ok(None);
    };
    let overlaps = |other: &&(String, IndexTemplate)| other.1.overlaps(template);
    let shown = |(name, other): &(String, IndexTemplate)| json!({"name": name, "index_patterns": other.index_patterns});
    let others: Vec<_> = all
        .iter()
        .filter(|(other, _)| *other != name)
        .map(|(other, template)| (other.clone(), template.clone()))
        .collect();
    let old: Vec<_> = legacy
        .get(None)?
        .into_iter()
        .map(|(name, template)| (name, template.parts))
        .collect();
    let overlapping: Vec<Value> = others
        .iter()
        .chain(&old)
        .filter(overlaps)
        .map(shown)
        .collect();
    let mut composed = components.compose(template.clone())?;
    composed.name_aliases(&index);
    let mappings = body::mappings(&composed)?;
    let mut shown = json!({
        "settings": body::nest(&composed.settings.unwrap_or_default()),
        "aliases": composed.aliases.unwrap_or_default(),
    });
    if mappings != json!({}) {
        shown["mappings"] = mappings;
    }
    Ok(Some(json!({"template": shown, "overlapping": overlapping})))
}

#[cfg(test)]
mod tests;
