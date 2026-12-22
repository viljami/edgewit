//! `PUT /{index}/_mapping` merges (spec §4, T-60): new fields are added, identical ones are a no-op, and any other
//! change is OpenSearch's `illegal_argument_exception`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/put-mapping/>

use super::{DEFAULT_DATE_FORMAT, FieldType, MappingUpdate, Mappings, Properties};
use crate::error::IndexError;

impl Mappings {
    /// Applies `update`: its `dynamic` when given, and its fields, added at any depth. On an error `self` may be
    /// partly changed, so callers merge into a copy (the catalog's `update` does).
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` with OpenSearch's message when a field changes type or date format, or an object
    /// meets a non-object.
    pub fn merge(&mut self, update: &MappingUpdate) -> Result<(), IndexError> {
        super::routing::merge(self.routing_required, update.routing_required)?;
        if let Some(dynamic) = update.dynamic {
            self.dynamic = dynamic;
            self.dynamic_set = true;
        }
        if let Some(meta) = &update.meta {
            self.meta = Some(meta.clone());
        }
        self.detection.merge(&update.detection);
        self.merge_access(update)?;
        for (path, given) in &update.options {
            let current = self.options.entry(path.clone()).or_default();
            for (param, value) in given {
                current.insert(param.clone(), value.clone());
            }
        }
        merge_properties(&mut self.properties, &update.properties, "")
    }
}

fn merge_properties(
    existing: &mut Properties,
    added: &Properties,
    prefix: &str,
) -> Result<(), IndexError> {
    for (name, field) in added {
        let path = format!("{prefix}{name}");
        match existing.get_mut(name) {
            None => {
                existing.insert(name.clone(), field.clone());
            }
            Some(current) => merge_field(current, field, &path)?,
        }
    }
    Ok(())
}

fn merge_field(current: &mut FieldType, added: &FieldType, path: &str) -> Result<(), IndexError> {
    match (current, added) {
        (FieldType::Object(current), FieldType::Object(added)) => {
            merge_properties(current, added, &format!("{path}."))
        }
        (FieldType::Text(current), FieldType::Text(added)) => {
            if current.analyzer != added.analyzer {
                let shown =
                    |name: &Option<String>| name.clone().unwrap_or_else(|| "default".to_owned());
                return Err(IndexError::illegal_argument(format!(
                    "Mapper for [{path}] conflicts with existing mapper:\n\tCannot update parameter [analyzer] from [{}] to [{}]",
                    shown(&current.analyzer),
                    shown(&added.analyzer)
                )));
            }
            current.search_analyzer.clone_from(&added.search_analyzer);
            merge_properties(&mut current.fields, &added.fields, &format!("{path}."))
        }
        (FieldType::Object(_), _) | (_, FieldType::Object(_)) => Err(IndexError::illegal_argument(
            format!("can't merge a non object mapping [{path}] with an object mapping"),
        )),
        (FieldType::Date(current), FieldType::Date(added)) if current != added => {
            let shown = |format: &Option<String>| {
                format.as_deref().unwrap_or(DEFAULT_DATE_FORMAT).to_owned()
            };
            Err(IndexError::illegal_argument(format!(
                "Mapper for [{path}] conflicts with existing mapper:\n\tCannot update parameter [format] from [{}] to [{}]",
                shown(current),
                shown(added)
            )))
        }
        (current, added) if current.name() != added.name() => {
            Err(IndexError::illegal_argument(format!(
                "mapper [{path}] cannot be changed from type [{}] to [{}]",
                current.name(),
                added.name()
            )))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests;
