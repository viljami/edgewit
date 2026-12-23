//! The `indices` part of `_cluster/stats`: the shards on the nodes asked, and what every index's mappings use.

use std::collections::{BTreeMap, BTreeSet};

use edgewit_core::catalog::IndexMeta;
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::metrics::Wanted;
use crate::cluster::report::{Copy, Placed, Reports, by_place};

/// The part's `wanted` sections: the started copies `placed` with the figures of `reports`, and the indices `metas`.
pub(super) fn section(
    placed: &[Placed],
    reports: &Reports,
    metas: &[IndexMeta],
    wanted: &Wanted,
) -> Value {
    let reported = by_place(reports);
    let sum = |primaries: bool, figure: fn(&Copy) -> u64| -> u64 {
        placed
            .iter()
            .filter(|copy| copy.primary || !primaries)
            .filter_map(|copy| reported.get(&(copy.uuid.as_str(), copy.shard, copy.node.as_str())))
            .map(|copy| figure(copy))
            .sum()
    };
    let count = placed
        .iter()
        .map(|copy| &copy.uuid)
        .collect::<BTreeSet<_>>();
    let mut out = Map::new();
    out.insert("count".to_owned(), count.len().into());
    let sections: [(&str, &dyn Fn() -> Value); 6] = [
        ("shards", &|| shards(placed)),
        (
            "docs",
            &|| json!({"count": sum(true, |copy| copy.figures.docs), "deleted": sum(true, |copy| copy.figures.deleted)}),
        ),
        (
            "store",
            &|| json!({"size_in_bytes": sum(false, |copy| copy.figures.bytes), "reserved_in_bytes": 0}),
        ),
        (
            "segments",
            &|| json!({"count": sum(false, |copy| copy.segments)}),
        ),
        (
            "mappings",
            &|| json!({"field_types": Uses::of(metas, field_types).render()}),
        ),
        ("analysis", &|| analysis(metas)),
    ];
    for (name, section) in sections {
        if wanted.index_metric(name) {
            out.insert(name.to_owned(), section());
        }
    }
    Value::Object(out)
}

/// The copies counted, and for one index the fewest, the most and the average.
fn shards(placed: &[Placed]) -> Value {
    let mut by_index: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    for copy in placed {
        let (all, primaries) = by_index.entry(&copy.uuid).or_default();
        *all += 1;
        *primaries += u32::from(copy.primary);
    }
    if by_index.is_empty() {
        return json!({});
    }
    let counts: Vec<(u32, u32)> = by_index.into_values().collect();
    let replication = |all: u32, primaries: u32| {
        if primaries == 0 {
            0.0
        } else {
            f64::from(all - primaries) / f64::from(primaries)
        }
    };
    let all: Vec<u32> = counts.iter().map(|one| one.0).collect();
    let primaries: Vec<u32> = counts.iter().map(|one| one.1).collect();
    let replications: Vec<f64> = counts.iter().map(|one| replication(one.0, one.1)).collect();
    let (total, total_primaries) = (all.iter().sum(), primaries.iter().sum());
    json!({
        "total": total,
        "primaries": total_primaries,
        "replication": replication(total, total_primaries),
        "index": {
            "shards": spread(&all),
            "primaries": spread(&primaries),
            "replication": spread(&replications),
        },
    })
}

/// The least, the most and the average of `values`.
fn spread<T: std::marker::Copy + PartialOrd + Into<f64> + Serialize>(values: &[T]) -> Value {
    let pick = |better: fn(&T, &T) -> bool| {
        let best = |a: T, b: T| if better(&b, &a) { b } else { a };
        values.iter().copied().reduce(best)
    };
    let count = f64::from(u32::try_from(values.len()).unwrap_or(u32::MAX));
    let sum: f64 = values.iter().map(|&value| value.into()).sum();
    json!({"min": pick(T::lt), "max": pick(T::gt), "avg": sum / count})
}

/// How often each name is used, and in how many indices.
#[derive(Debug, Default)]
struct Uses(BTreeMap<String, (u64, u64)>);

impl Uses {
    /// The names `find` gives for each of `metas`.
    fn of(metas: &[IndexMeta], find: impl Fn(&IndexMeta) -> Vec<String>) -> Self {
        let mut uses = Self::default();
        for meta in metas {
            let names = find(meta);
            for name in names.iter().collect::<BTreeSet<_>>() {
                uses.0.entry(name.clone()).or_default().1 += 1;
            }
            for name in names {
                uses.0.entry(name).or_default().0 += 1;
            }
        }
        uses
    }

    fn render(&self) -> Value {
        self.0
            .iter()
            .map(|(name, (count, indices))| {
                json!({"name": name, "count": count, "index_count": indices})
            })
            .collect()
    }
}

/// Every field of `meta` as its mapping describes it, objects and multi-fields too.
fn fields(meta: &IndexMeta) -> Vec<Value> {
    let mut found = Vec::new();
    let mut open = vec![meta.mappings.render()];
    while let Some(mapping) = open.pop() {
        for inner in ["properties", "fields"] {
            let inner = mapping.get(inner).and_then(Value::as_object);
            open.extend(inner.into_iter().flat_map(Map::values).cloned());
        }
        found.push(mapping);
    }
    // The first one is the document itself.
    found.split_off(1)
}

fn field_types(meta: &IndexMeta) -> Vec<String> {
    let kind = |field: &Value| field["type"].as_str().unwrap_or("object").to_owned();
    fields(meta).iter().map(kind).collect()
}

/// The parts of `settings.index.analysis` of `meta` under `part`, by name.
fn defined(meta: &IndexMeta, part: &str) -> Map<String, Value> {
    let settings = edgewit_core::render::index(meta);
    let parts = &settings["settings"]["index"]["analysis"][part];
    parts.as_object().cloned().unwrap_or_default()
}

/// The analyzers, tokenizers and filters of the indices: those they define, by type, and OpenSearch's own, by name.
fn analysis(metas: &[IndexMeta]) -> Value {
    let types = |part: &'static str, default: &'static str| {
        Uses::of(metas, move |meta| {
            let kind = |defined: &Value| defined["type"].as_str().unwrap_or(default).to_owned();
            defined(meta, part).values().map(kind).collect()
        })
        .render()
    };
    // What the index's own analyzers and normalizers are made of and the index does not define.
    let parts = |part: &'static str| {
        Uses::of(metas, move |meta| {
            let own = defined(meta, part);
            let analyzers = defined(meta, "analyzer").into_iter();
            let made = analyzers.flat_map(|(_, analyzer)| strings(&analyzer[part]));
            made.filter(|name| !own.contains_key(name)).collect()
        })
        .render()
    };
    let analyzers = Uses::of(metas, |meta| {
        let own = defined(meta, "analyzer");
        fields(meta)
            .iter()
            .flat_map(|field| {
                ["analyzer", "search_analyzer", "search_quote_analyzer"]
                    .iter()
                    .flat_map(|name| strings(&field[name]))
            })
            .filter(|name| !own.contains_key(name))
            .collect()
    });
    json!({
        "char_filter_types": types("char_filter", "custom"),
        "tokenizer_types": types("tokenizer", "custom"),
        "filter_types": types("filter", "custom"),
        "analyzer_types": types("analyzer", "custom"),
        "built_in_char_filters": parts("char_filter"),
        "built_in_tokenizers": parts("tokenizer"),
        "built_in_filters": parts("filter"),
        "built_in_analyzers": analyzers.render(),
    })
}

/// A string, or a list of them.
fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::String(one) => vec![one.clone()],
        Value::Array(many) => many.iter().flat_map(strings).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
