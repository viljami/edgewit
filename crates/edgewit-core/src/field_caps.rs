//! `_field_caps`: what each field matching a pattern is, per type, across indices (spec §4, M11).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/field-caps/>

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::{
    catalog::{IndexMeta, glob_matches},
    fields,
    mapping::{FieldType, Mappings, derived::DERIVED},
};

/// The metadata fields every OpenSearch index has, with whether each is searchable and aggregatable, and the type
/// family OpenSearch reports for it.
const METADATA: &[(&str, &str, bool, bool)] = &[
    (
        "_data_stream_timestamp",
        "_data_stream_timestamp",
        false,
        false,
    ),
    ("_doc_count", "long", false, false),
    ("_feature", "_feature", false, false),
    ("_field_names", "_field_names", true, false),
    ("_id", "_id", true, true),
    ("_ignored", "_ignored", true, false),
    ("_index", "_index", true, true),
    ("_nested_path", "_nested_path", true, false),
    ("_routing", "_routing", true, false),
    ("_seq_no", "_seq_no", true, true),
    ("_source", "_source", false, false),
    ("_version", "_version", false, false),
];

/// Whether every index has the metadata field `name`.
pub(crate) fn is_metadata(name: &str) -> bool {
    METADATA.iter().any(|(known, ..)| *known == name)
}

/// One field's capabilities in one index.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Caps {
    family: &'static str,
    searchable: bool,
    aggregatable: bool,
    /// The texts that its `meta` has.
    meta: Map<String, Value>,
}

/// The type families a field has, each with its indices and the field's capabilities there.
type Families<'a> = BTreeMap<&'static str, Vec<(&'a str, Caps)>>;

/// The response body: the fields of `indices` whose full dotted names match one of `patterns`. With
/// `include_unmapped`, a field missing from some indices gets an `unmapped` entry for them.
#[must_use]
pub fn render(indices: &[IndexMeta], patterns: &[&str], include_unmapped: bool) -> Value {
    let mut names: Vec<&str> = indices.iter().map(|meta| meta.name.as_str()).collect();
    names.sort_unstable();
    // field -> family -> its indices, with the field's caps in each
    let mut found: BTreeMap<String, Families> = BTreeMap::new();
    for meta in indices {
        for (field, caps) in index_caps(meta, patterns) {
            found
                .entry(field)
                .or_default()
                .entry(caps.family)
                .or_default()
                .push((&meta.name, caps));
        }
    }
    let fields: Map<String, Value> = found
        .into_iter()
        .map(|(field, mut types)| {
            if include_unmapped {
                let mapped: Vec<&str> = types.values().flatten().map(|(name, _)| *name).collect();
                let unmapped: Vec<&str> = names
                    .iter()
                    .copied()
                    .filter(|name| !mapped.contains(name))
                    .collect();
                if !unmapped.is_empty() {
                    let caps = Caps {
                        family: "unmapped",
                        searchable: false,
                        aggregatable: false,
                        meta: Map::new(),
                    };
                    types.insert(
                        "unmapped",
                        unmapped
                            .into_iter()
                            .map(|name| (name, caps.clone()))
                            .collect(),
                    );
                }
            }
            let many = types.len() > 1;
            let types: Map<String, Value> = types
                .into_iter()
                .map(|(family, mut list)| {
                    list.sort_unstable_by_key(|(name, _)| *name);
                    let without = |can: fn(&Caps) -> bool| -> Vec<&str> {
                        let lacking = list.iter().filter(|(_, caps)| !can(caps));
                        lacking.map(|(name, _)| *name).collect()
                    };
                    let mut out = json!({ "type": family });
                    for (can, lacking) in [
                        ("searchable", without(|caps| caps.searchable)),
                        ("aggregatable", without(|caps| caps.aggregatable)),
                    ] {
                        out[can] = lacking.is_empty().into();
                        // Named only when the indices differ.
                        if !lacking.is_empty() && lacking.len() < list.len() {
                            out[format!("non_{can}_indices")] = json!(lacking);
                        }
                    }
                    let texts = metas(list.iter().map(|(_, caps)| &caps.meta));
                    if !texts.is_empty() {
                        out["meta"] = json!(texts);
                    }
                    if many {
                        let names: Vec<&str> = list.iter().map(|(name, _)| *name).collect();
                        out["indices"] = json!(names);
                    }
                    (family.to_owned(), out)
                })
                .collect();
            (field, Value::Object(types))
        })
        .collect();
    json!({ "indices": names, "fields": fields })
}

/// The texts that fields have under each name of their `meta`, in order.
fn metas<'a>(
    of: impl Iterator<Item = &'a Map<String, Value>>,
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
    let mut out: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (name, text) in of.flatten() {
        out.entry(name).or_default().extend(text.as_str());
    }
    out
}

/// The matching fields of one index: metadata fields, mapped leaves, and the objects above those leaves.
fn index_caps(meta: &IndexMeta, patterns: &[&str]) -> Vec<(String, Caps)> {
    let matches = |name: &str| patterns.iter().any(|pattern| glob_matches(pattern, name));
    let join = ("_parent_join", "parent_join", false, false);
    let join = meta.mappings.join().map(|_| &join);
    let is_mapped = meta.mappings.render() != json!({});
    let mut out: BTreeMap<String, Caps> = METADATA
        .iter()
        .chain(join)
        // An index without a mapping has none.
        .filter(|(name, ..)| matches(name) && is_mapped)
        .map(|&(name, family, searchable, aggregatable)| {
            (
                name.to_owned(),
                Caps {
                    family,
                    searchable,
                    aggregatable,
                    meta: Map::new(),
                },
            )
        })
        .collect();
    let aliases = meta.mappings.aliases().into_iter();
    let of_derived = aliases.filter(|(_, target)| meta.mappings.derived.contains_key(*target));
    let derived = meta.mappings.derived.keys().cloned();
    let derived = derived.chain(of_derived.map(|(name, _)| name));
    for name in derived.filter(|name| matches(name)) {
        out.insert(
            name,
            Caps {
                family: DERIVED,
                searchable: false,
                aggregatable: true,
                meta: Map::new(),
            },
        );
    }
    // The paths inside a `flat_object` are in no mapping: only their names ask for them.
    let inside = patterns
        .iter()
        .map(|path| (*path).to_owned())
        .filter(|path| {
            !path.contains('*') && meta.mappings.flat(&meta.mappings.target(path)).is_some()
        });
    for leaf in fields::leaves(&meta.mappings).into_iter().chain(inside) {
        if !matches(&leaf) {
            continue;
        }
        if let Some(field) = fields::lookup(&meta.mappings, &leaf) {
            out.insert(
                leaf.clone(),
                leaf_caps(&meta.mappings, &meta.mappings.target(&leaf), field),
            );
        }
        // Those of an alias are its target's, as in OpenSearch.
        let target = meta.mappings.target(&leaf);
        let mut parent = &*target;
        while let Some(dot) = parent.rfind('.') {
            parent = &parent[..dot];
            if let Some(FieldType::Object(_)) = fields::lookup(&meta.mappings, parent) {
                out.entry(parent.to_owned()).or_insert(Caps {
                    family: "object",
                    searchable: false,
                    aggregatable: false,
                    meta: Map::new(),
                });
            }
        }
    }
    out.into_iter().collect()
}

/// The capabilities of a field mapped at `path`: a `text` field has no per-document values to
/// aggregate without `fielddata`. One with
/// `index: false` is not called searchable, though its doc values can be searched.
fn leaf_caps(mappings: &Mappings, path: &str, field: &FieldType) -> Caps {
    Caps {
        family: mappings.type_name(path, field),
        searchable: mappings.is_indexed(path)
            && !matches!(
                field,
                FieldType::Binary(_)
                    | FieldType::Hll(_)
                    | FieldType::Knn(_)
                    | FieldType::RankFeatures
                    | FieldType::SparseVector
                    | FieldType::Percolator
            )
            || matches!(
                field,
                FieldType::GeoPoint
                    | FieldType::GeoShape(_)
                    | FieldType::XyPoint
                    | FieldType::XyShape(_)
            ),
        aggregatable: mappings.has_doc_values(path)
            && mappings.flat(path).is_none()
            && match field {
                FieldType::Text(_) => mappings.has_fielddata(path),
                FieldType::Object(_)
                | FieldType::Completion(_)
                | FieldType::RankFeature
                | FieldType::RankFeatures
                | FieldType::SparseVector
                | FieldType::Percolator
                | FieldType::XyPoint
                | FieldType::XyShape(_) => false,
                _ => true,
            },
        meta: mappings.field_meta(path).cloned().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests;
