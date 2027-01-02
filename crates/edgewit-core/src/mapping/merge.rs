//! `PUT /{index}/_mapping` merges (spec §4, T-60): new fields are added, identical ones are a no-op, and any other
//! change is OpenSearch's `illegal_argument_exception`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/put-mapping/>

use std::sync::Arc;

use super::{
    FieldType, MappingUpdate, Mappings, Properties, SearchedBy, completion::contexts, date, derived,
};
use crate::{aggs::render::java_double, analysis::registry::Analyzers, error::IndexError};

impl Mappings {
    /// Applies `update`: its `dynamic` when given, and its fields, added at any depth. On an error `self` may be
    /// partly changed, so callers merge into a copy (the catalog's `update` does).
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` with OpenSearch's message when a field changes type or date format, or an object
    /// meets a non-object.
    pub fn merge(&mut self, update: &MappingUpdate) -> Result<(), IndexError> {
        self.check_semantic(update)?;
        self.take(update).map_err(|refused| update.of_text(refused))
    }

    fn take(&mut self, update: &MappingUpdate) -> Result<(), IndexError> {
        super::routing::merge(self.routing_required, update.routing_required)?;
        self.source.merge(update.source.as_ref())?;
        if let Some(dynamic) = update.dynamic {
            self.dynamic = dynamic;
            self.dynamic_set = true;
        }
        if let Some(meta) = &update.meta {
            self.meta = Some(meta.clone());
        }
        self.detection.merge(&update.detection);
        self.check_normalizers(&update.options)?;
        self.check_counters(&update.options)?;
        self.check_relations(update)?;
        self.merge_access(update)?;
        for (path, given) in &update.options {
            let current = self.options.entry(path.clone()).or_default();
            for (param, value) in given {
                current.insert(param.clone(), value.clone());
            }
        }
        derived::check(&self.derived, &update.properties)?;
        merge_properties(&mut self.properties, &update.properties, "")?;
        derived::merge(&mut self.derived, &update.derived, &self.properties)?;
        self.check_copies()?;
        self.bind(&self.analyzers.clone())
    }

    /// Gives each text field its analyzers from `analyzers`, those of the index, and checks that they have the normalizers
    /// of the `keyword` fields.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` or `mapper_parsing_exception` for a name that the index has no analyzer for.
    pub fn bind(&mut self, analyzers: &Arc<Analyzers>) -> Result<(), IndexError> {
        self.analyzers = Arc::clone(analyzers);
        bind_properties(&mut self.properties, analyzers, self.knn)?;
        contexts::check(self)?;
        self.check_counters(&self.options)?;
        self.check_similarities(&self.options)?;
        self.check_normalizers(&self.options)
    }
}

fn bind_properties(
    properties: &mut Properties,
    analyzers: &Analyzers,
    knn: SearchedBy,
) -> Result<(), IndexError> {
    for (name, field) in properties {
        let (main, fields) = field.parts_mut();
        match main {
            FieldType::Object(inner) => bind_properties(inner, analyzers, knn)?,
            FieldType::Text(text) => {
                text.bind(analyzers)?;
                bind_properties(&mut text.fields, analyzers, knn)?;
            }
            FieldType::Completion(field) => field.bind(analyzers)?,
            FieldType::Knn(field) => field.bind(name, knn)?,
            _ => {}
        }
        if let Some(fields) = fields {
            bind_properties(fields, analyzers, knn)?;
        }
    }
    Ok(())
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
            Some(current) => {
                merge_field(current.parts_mut().0, field.main(), &path)?;
                let mut fields = current.fields().clone();
                merge_properties(&mut fields, field.fields(), &format!("{path}."))?;
                if fields != *current.fields() {
                    *current = current.clone().with_fields(fields);
                }
            }
        }
    }
    Ok(())
}

/// Refuses to change a parameter of the field at `path` that has other values in `to` than in `from`.
fn unchanged(path: &str, from: &[(&str, String)], to: &[(&str, String)]) -> Result<(), IndexError> {
    let pairs = from.iter().zip(to).filter(|(from, to)| from != to);
    let changed: Vec<String> = pairs
        .map(|((param, from), (_, to))| {
            format!("\n\tCannot update parameter [{param}] from [{from}] to [{to}]")
        })
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "Mapper for [{path}] conflicts with existing mapper:{}",
        changed.concat()
    )))
}

fn merge_field(current: &mut FieldType, added: &FieldType, path: &str) -> Result<(), IndexError> {
    match (current, added) {
        (FieldType::Object(current), FieldType::Object(added)) => {
            merge_properties(current, added, &format!("{path}."))
        }
        (FieldType::Text(current), FieldType::Text(added))
            if current.type_name() == added.type_name() =>
        {
            current.search_analyzer.clone_from(&added.search_analyzer);
            current
                .search_quote_analyzer
                .clone_from(&added.search_quote_analyzer);
            Ok(())
        }
        (FieldType::Completion(current), FieldType::Completion(added)) => {
            unchanged(path, &current.fixed_params(), &added.fixed_params())?;
            current.merge(added);
            Ok(())
        }
        (FieldType::GeoShape(current), FieldType::GeoShape(added))
        | (FieldType::XyShape(current), FieldType::XyShape(added)) => {
            current.merge(added);
            Ok(())
        }
        (FieldType::Knn(current), FieldType::Knn(added))
            if current.names_a_model() == added.names_a_model() =>
        {
            unchanged(path, &current.fixed_params(), &added.fixed_params())
        }
        (FieldType::Object(_), _) | (_, FieldType::Object(_)) => Err(IndexError::illegal_argument(
            format!("can't merge a non object mapping [{path}] with an object mapping"),
        )),
        (FieldType::Alias(current), FieldType::Alias(added)) => {
            current.clone_from(added);
            Ok(())
        }
        (FieldType::Alias(_), _) => Err(IndexError::illegal_argument(format!(
            "Cannot merge a field alias mapping [{path}] with a mapping that is not for a field alias."
        ))),
        (current, FieldType::Alias(_)) => Err(IndexError::illegal_argument(format!(
            "mapper [{path}] cannot be changed from type [{}] to [FieldAliasMapper]",
            current.name()
        ))),
        (FieldType::Date(current), FieldType::Date(added))
        | (FieldType::DateNanos(current), FieldType::DateNanos(added)) => unchanged(
            path,
            &date::shown(current.as_deref()),
            &date::shown(added.as_deref()),
        ),
        (FieldType::Range(current), FieldType::Range(added)) if current.name() == added.name() => {
            merge_field(current, added, path)
        }
        (FieldType::ScaledFloat(current), FieldType::ScaledFloat(added)) if current != added => {
            Err(IndexError::illegal_argument(format!(
                "Mapper for [{path}] conflicts with existing mapper:\n\tCannot update parameter [scaling_factor] from \
                 [{}] to [{}]",
                java_double(current.get()),
                java_double(added.get())
            )))
        }
        (current, added)
            if current.name() != added.name() || matches!(current, FieldType::Knn(_)) =>
        {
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
