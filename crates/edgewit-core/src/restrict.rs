//! Document- and field-level security applied to a search (ADR 0040): what a user may read of an index. A
//! [`Restriction`] adds a query every document must match, as an alias filter does, and hides fields: they leave the
//! mappings the search compiles against, so a query, sort, aggregation or `fields` on them finds an unmapped field,
//! and they leave the `_source` of hits, `top_hits` and highlights included.
//! <https://docs.opensearch.org/latest/security/access-control/document-level-security/>
//! <https://docs.opensearch.org/latest/security/access-control/field-level-security/>

use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use serde_json::{Map, Value};

pub mod mask;

pub use mask::{Mask, Masked};

use crate::{
    catalog::{IndexMeta, glob_matches},
    mapping::{FieldType, Mappings, Properties, Restricted},
    search::{
        Filters, Target, aliased,
        query::{Bool, Query},
    },
};

/// What a user may read of one index.
#[derive(Debug, Clone, Default)]
pub struct Restriction {
    /// The documents that can be read: those this query matches. `None`: all of them.
    pub query: Option<Query>,
    /// The fields that can be read. `None`: all of them.
    pub fields: Option<Arc<FieldRule>>,
    /// The fields whose string values are masked. `None`: none.
    pub masks: Option<Masked>,
}

impl Restriction {
    /// The restriction of `queries` (a document is shown when any one matches) and of `fields` rules.
    #[must_use]
    pub fn new(queries: Vec<Query>, fields: &[Vec<String>]) -> Self {
        let query = match queries.len() {
            0 => None,
            1 => queries.into_iter().next(),
            _ => Some(Query::Bool(Bool {
                should: queries,
                minimum_should_match: Some("1".to_owned()),
                boost: 1.0,
                ..Bool::default()
            })),
        };
        Self {
            query,
            fields: (!fields.is_empty()).then(|| Arc::new(FieldRule::new(fields))),
            masks: None,
        }
    }
}

/// The query that every document shown matches, which reads the hidden fields too. Compared by identity.
#[derive(Debug, Clone)]
pub struct Shown(pub Arc<Query>);

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Shown {}

impl IndexMeta {
    /// The query of the user's role, when it hides documents.
    #[must_use]
    pub fn role(&self) -> Option<&Query> {
        self.shown_documents.as_ref().map(|shown| &*shown.0)
    }
}

/// Restrictions by index name.
pub type Restrictions = BTreeMap<String, Restriction>;

/// `targets` and their alias `filters` with `restrictions` applied: each restricted index gets its query as one more
/// filter, which reads the hidden fields too, and mappings without them.
#[must_use]
pub fn apply(
    targets: Vec<Target>,
    mut filters: Filters,
    restrictions: &Restrictions,
) -> (Vec<Target>, Filters) {
    for (index, restriction) in restrictions {
        if let Some(query) = &restriction.query {
            let joined = match filters.remove(index) {
                Some(alias) => Query::Bool(Bool {
                    filter: vec![alias, query.clone()],
                    boost: 1.0,
                    ..Bool::default()
                }),
                None => query.clone(),
            };
            filters.insert(index.clone(), Query::AllFields(Box::new(joined)));
        }
    }
    let targets = targets
        .into_iter()
        .map(|(meta, shard)| (restrict_meta(meta, restrictions), shard))
        .collect();
    (targets, filters)
}

/// `meta` with the fields its restriction hides taken out of its mappings, and the rule and masks kept for
/// `_source`.
#[must_use]
pub fn restrict_meta(mut meta: IndexMeta, restrictions: &Restrictions) -> IndexMeta {
    let Some(restriction) = restrictions.get(&meta.name) else {
        return meta;
    };
    let all = Arc::new(meta.mappings.clone());
    if let Some(rule) = &restriction.fields {
        meta.mappings = rule.mappings(&meta.mappings);
        meta.mappings.drop_aliases(&|target| !rule.shows(target));
        meta.shown_fields = Some(Arc::clone(rule));
    }
    if let Some(masks) = &restriction.masks {
        // What reads a masked field is refused by its name, which another name must not get around.
        // An alias of a `flat_object` would name the masked values in it.
        let mappings = meta.mappings.clone();
        meta.mappings
            .drop_aliases(&|target| masks.0.masks(target) || mappings.flat(target).is_some());
    }
    // The query of the role may name what was taken out.
    let restricted = Restricted {
        all,
        hides_fields: restriction.fields.is_some(),
        searched: None,
        shown: None,
    };
    meta.mappings.restricted = Some(restricted.clone());
    if let Some(masks) = &restriction.masks {
        let mut searched = mask::unmasked(&*masks.0, &meta.mappings);
        searched.restricted = Some(Restricted {
            shown: Some(Arc::new(meta.mappings.clone())),
            ..restricted.clone()
        });
        meta.mappings.restricted = Some(Restricted {
            searched: Some(Arc::new(searched)),
            ..restricted
        });
    }
    meta.masked_fields.clone_from(&restriction.masks);
    meta.shown_documents = restriction.query.as_ref().map(|query| {
        let query = Query::AllFields(Box::new(query.clone()));
        Shown(Arc::new(
            aliased::query(
                &query,
                &meta.mappings,
                Some(crate::search::metadata::Names::of(&meta)),
            )
            .into_owned(),
        ))
    });
    meta
}

/// A stored `_source` as a request sees it: what the mappings show of it (ADR 0365), and of that what [`source`] does.
/// Empty when the mappings show none.
#[must_use]
pub fn shown<'a>(meta: &IndexMeta, bytes: &'a [u8]) -> Cow<'a, [u8]> {
    let rule = &meta.mappings.source;
    if rule.is_whole() || !rule.enabled {
        let bytes = if rule.enabled { bytes } else { b"" };
        return if bytes.is_empty() {
            Cow::Borrowed(bytes)
        } else {
            source(meta, bytes)
        };
    }
    let text = String::from_utf8_lossy(bytes);
    let text = rule.text(&text);
    Cow::Owned(source(meta, text.as_bytes()).into_owned())
}

/// A stored `_source` as `meta`'s restriction lets it be read: without hidden fields, with masked ones masked.
#[must_use]
pub fn source<'a>(meta: &IndexMeta, bytes: &'a [u8]) -> Cow<'a, [u8]> {
    if meta.shown_fields.is_none() && meta.masked_fields.is_none() {
        return Cow::Borrowed(bytes);
    }
    let Ok(Value::Object(object)) = serde_json::from_slice(bytes) else {
        return Cow::Owned(b"{}".to_vec());
    };
    let shown = match &meta.shown_fields {
        Some(rule) => rule.source(object),
        None => object,
    };
    let shown = match &meta.masked_fields {
        Some(masks) => mask::source(&*masks.0, &meta.mappings, shown),
        None => shown,
    };
    Cow::Owned(serde_json::to_vec(&shown).unwrap_or_default())
}

/// Field-level security: the fields of an index that can be read, from the `fls` rules of the grants that apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldRule(Vec<Rule>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rule {
    /// Only fields these patterns name.
    Show(Vec<String>),
    /// Every field but those these patterns name (written `~name`).
    Hide(Vec<String>),
}

impl FieldRule {
    /// The rule of `fls` lists, one per grant: a field is shown when any one list shows it. A pattern names a field
    /// and everything under it: `user` names `user.name`, `title` names its subfield `title.keyword`.
    #[must_use]
    pub fn new(fls: &[Vec<String>]) -> Self {
        Self(
            fls.iter()
                .map(|entries| {
                    let hidden: Vec<String> = entries
                        .iter()
                        .filter_map(|entry| entry.strip_prefix('~').map(str::to_owned))
                        .collect();
                    if hidden.is_empty() {
                        Rule::Show(entries.clone())
                    } else {
                        Rule::Hide(hidden)
                    }
                })
                .collect(),
        )
    }

    /// Whether the field at the dotted `path` can be read.
    #[must_use]
    pub fn shows(&self, path: &str) -> bool {
        self.0.iter().any(|rule| match rule {
            Rule::Show(patterns) => names(patterns, path),
            Rule::Hide(patterns) => !names(patterns, path),
        })
    }

    /// Whether the `flat_object` at `path` can be read with everything in it. One that hides a part cannot be searched
    /// at all, as a search of the field finds the values of every part.
    fn shows_all_of(&self, path: &str) -> bool {
        let inside = format!("{path}.");
        let may_name = |pattern: &String| {
            let start = pattern.split('*').next().unwrap_or_default();
            start.starts_with(&inside) || start.len() < pattern.len() && inside.starts_with(start)
        };
        self.0.iter().any(|rule| match rule {
            Rule::Show(patterns) => names(patterns, path),
            Rule::Hide(patterns) => !names(patterns, path) && !patterns.iter().any(may_name),
        })
    }

    /// `source` without the fields that cannot be read. An object or array left empty goes too.
    #[must_use]
    pub fn source(&self, source: Map<String, Value>) -> Map<String, Value> {
        self.object(source, "")
    }

    fn object(&self, object: Map<String, Value>, prefix: &str) -> Map<String, Value> {
        object
            .into_iter()
            .filter_map(|(name, value)| {
                let path = join(prefix, &name);
                self.value(value, &path).map(|value| (name, value))
            })
            .collect()
    }

    fn value(&self, value: Value, path: &str) -> Option<Value> {
        match value {
            Value::Object(object) if !object.is_empty() => {
                let kept = self.object(object, path);
                (!kept.is_empty()).then_some(Value::Object(kept))
            }
            Value::Array(items) if !items.is_empty() => {
                let kept: Vec<Value> = items
                    .into_iter()
                    .filter_map(|item| self.value(item, path))
                    .collect();
                (!kept.is_empty()).then_some(Value::Array(kept))
            }
            leaf => self.shows(path).then_some(leaf),
        }
    }

    /// `mappings` without the fields that cannot be read. A text field that cannot be read takes its subfields
    /// with it; an object left without fields goes too.
    #[must_use]
    pub fn mappings(&self, mappings: &Mappings) -> Mappings {
        let mut derived = mappings.derived.clone();
        derived.retain(|name, _| self.shows_all_of(name));
        Mappings {
            derived,
            properties: self.properties(&mappings.properties, ""),
            ..mappings.clone()
        }
    }

    fn properties(&self, properties: &Properties, prefix: &str) -> Properties {
        let mut out = Properties::new();
        for (name, field) in properties {
            let path = join(prefix, name);
            let kept = match field {
                FieldType::Object(inner) if !inner.is_empty() => {
                    let kept = self.properties(inner, &path);
                    (!kept.is_empty()).then_some(FieldType::Object(kept))
                }
                FieldType::FlatObject
                | FieldType::RankFeatures
                | FieldType::SparseVector
                | FieldType::Percolator => self.shows_all_of(&path).then(|| field.clone()),
                field => self.shows(&path).then(|| {
                    let fields = self.properties(field.fields(), &path);
                    field.clone().with_fields(fields)
                }),
            };
            if let Some(kept) = kept {
                out.insert(name.clone(), kept);
            }
        }
        out
    }
}

/// Whether one of `patterns` names `path` or an object above it.
fn names(patterns: &[String], path: &str) -> bool {
    let mut end = path.len();
    loop {
        let prefix = &path[..end];
        if patterns.iter().any(|pattern| glob_matches(pattern, prefix)) {
            return true;
        }
        match prefix.rfind('.') {
            Some(dot) => end = dot,
            None => return false,
        }
    }
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

#[cfg(test)]
mod tests;
