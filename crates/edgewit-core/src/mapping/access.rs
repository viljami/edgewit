//! What a field's mapping parameters allow (ADR 0112): `index: false` and `doc_values: false` decide how it can be
//! searched, sorted and aggregated, and `ignore_above` which of its values are indexed at all.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    FieldType, MappingUpdate, Mappings, constant, feature, given as shared, malformed, normalizer,
    plane, shape, sparse, token_count, wildcard, words,
};
use crate::{error::IndexError, fields};

/// What an index keeps of the values of a `keyword` with `index: false` (ADR 0231).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unindexed {
    /// Terms and a column: an index of an older release.
    #[default]
    Terms,
    Columns,
}

impl Mappings {
    /// Whether the field at `path` is indexed: `true` unless its mapping says `index: false`.
    #[must_use]
    pub fn is_indexed(&self, path: &str) -> bool {
        !self.follows_options || !is_off(self.given(path), "index")
    }

    /// Whether the values of the `keyword` field at `path` are terms of the index; if not, only its column has them.
    #[must_use]
    pub fn has_terms(&self, path: &str) -> bool {
        self.unindexed == Unindexed::Terms || self.is_indexed(path)
    }

    /// Whether the field at `path` has doc values: `true` unless its mapping says `doc_values: false`; a metadata
    /// field has none.
    #[must_use]
    pub fn has_doc_values(&self, path: &str) -> bool {
        fields::metadata(path).is_none()
            && (!self.follows_options || !is_off(self.given(path), "doc_values"))
    }

    /// Whether the `keyword` field at `path` leaves `text` out: it is longer than `ignore_above`, as Java counts it.
    #[must_use]
    pub fn ignores(&self, path: &str, text: &str) -> bool {
        let limit = || {
            self.options
                .get(path)?
                .get("ignore_above")
                .and_then(Value::as_u64)
        };
        self.follows_options
            && limit().is_some_and(|limit| text.encode_utf16().count() as u64 > limit)
    }

    /// The fields `update` maps that these mappings already have, which must keep their `index`, `doc_values` and
    /// `normalizer`. One that says nothing of `ignore_above`, `ignore_malformed` or `split_queries_on_whitespace` goes back to
    /// having none.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for the first field that would change.
    pub(super) fn merge_access(&mut self, update: &MappingUpdate) -> Result<(), IndexError> {
        for path in fields::leaves_of(&update.properties) {
            let Some(field) = fields::lookup_in(&self.properties, &path) else {
                continue;
            };
            let [from, to] =
                [&self.options, &update.options].map(|of| wildcard::name_of(of, &path, field));
            let given = fields::lookup_in(&update.properties, &path);
            if given == Some(field) && from != to {
                return Err(IndexError::illegal_argument(format!(
                    "mapper [{path}] cannot be changed from type [{from}] to [{to}]"
                )));
            }
            if matches!(
                (given, field),
                (Some(FieldType::FlatObject), FieldType::FlatObject)
            ) && is_off(self.options.get(&path), "index")
                != is_off(update.options.get(&path), "index")
            {
                return Err(IndexError::illegal_argument(format!(
                    "Mapper for [{path}] conflicts with existing mapping:\n[mapper [{path}] has different [index] \
                     values, mapper [{path}] has different [index_options] values]"
                )));
            }
            if let (Some(FieldType::GeoShape(_)), FieldType::GeoShape(_)) = (given, field) {
                shape::unchanged(&self.options, &update.options, &path)?;
                shared::reset(&mut self.options, &path);
                continue;
            }
            if given.is_some_and(|given| given.name() == field.name()) && plane::is_on(field) {
                shape::unchanged(&self.options, &update.options, &path)?;
                plane::reset(&mut self.options, &path);
                continue;
            }
            let mut fixed: Vec<(&str, String, String)> = Vec::new();
            let kept_as = |field: &FieldType| match field {
                FieldType::Binary(_) | FieldType::Hll(_) => field.name(),
                _ => "",
            };
            // One that keeps these in its own way on one side only changes its type, which is refused as such.
            let comparable = given.is_none_or(|given| kept_as(given) == kept_as(field));
            if self.follows_options && comparable {
                let (current, given) = (self.options.get(&path), update.options.get(&path));
                fixed.extend(["index", "doc_values"].map(|param| {
                    let is_on = |options| (!is_off(options, param)).to_string();
                    let name = match (param, field) {
                        ("index", FieldType::Binary(_)) => "store",
                        _ => param,
                    };
                    (name, is_on(current), is_on(given))
                }));
            }
            if let Some(given) = given
                && given.name() == field.name()
            {
                fixed.extend(words::fixed(
                    field,
                    [self.options.get(&path), update.options.get(&path)],
                    [field, given].map(FieldType::analyzer_params),
                ));
                let [from, to] = [&self.options, &update.options].map(|options| {
                    let mut fixed = shared::fixed(options, &path, field);
                    fixed.extend(token_count::fixed(options, &path));
                    fixed.extend(feature::fixed(options, &path, field));
                    let constant = constant::value_of(options, &path);
                    fixed.extend(constant.map(|value| ("value", value.to_owned())));
                    fixed
                });
                let pairs = from.into_iter().zip(to);
                fixed.extend(pairs.map(|((param, from), (_, to))| (param, from, to)));
            }
            if let (FieldType::Hll(from), Some(FieldType::Hll(to))) = (field, given) {
                fixed.push(("precision", from.to_string(), to.to_string()));
            }
            if given == Some(field) {
                let name = |options| normalizer::name_of(options, &path).to_owned();
                fixed.push(("normalizer", name(&self.options), name(&update.options)));
            }
            let mut changed: Vec<String> = fixed
                .into_iter()
                .filter(|(_, from, to)| from != to)
                .map(|(param, from, to)| {
                    format!("\n\tCannot update parameter [{param}] from [{from}] to [{to}]")
                })
                .collect();
            changed.extend(sparse::changed(&self.options, &update.options, &path));
            if !changed.is_empty() {
                return Err(IndexError::illegal_argument(format!(
                    "Mapper for [{path}] conflicts with existing mapper:{}",
                    changed.concat()
                )));
            }
            normalizer::reset(&mut self.options, &path);
            malformed::reset(&mut self.options, &path);
            shared::reset(&mut self.options, &path);
            if self.follows_options
                && let Some(options) = self.options.get_mut(&path)
            {
                options.remove("ignore_above");
            }
        }
        Ok(())
    }
}

pub(super) fn is_off(options: Option<&serde_json::Map<String, Value>>, param: &str) -> bool {
    options.and_then(|options| options.get(param)) == Some(&Value::Bool(false))
}
