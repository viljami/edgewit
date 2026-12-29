//! One shard's part of `_stats`, in OpenSearch's shape. What Edgewit has nothing of, such as a cache of queries, is zero.

use std::{collections::BTreeMap, time::Duration};

use serde_json::{Map, Value, json};

use super::Asked;
use crate::{
    catalog::{IndexMeta, glob_matches},
    fields,
    mapping::FieldType,
    search::{column::kept, repeated::shelf::Counts},
    shard::{
        Shard,
        counters::{Snapshot, groups::Group, timed::Times},
    },
    units::time_text,
};

/// What one shard's section is made of; zero for a node without indices.
#[derive(Default)]
pub(super) struct Figures {
    docs: u64,
    deleted: u64,
    segments: usize,
    bytes: u64,
    counters: Snapshot,
    groups: BTreeMap<String, Group>,
    /// The request cache.
    answers: Counts,
    /// The bytes that are kept of each field for sorting and aggregations.
    fielddata: BTreeMap<String, u64>,
    /// The fields of the type `completion`.
    completion: Vec<String>,
    /// The bytes of each kind of file, by its ending.
    files: BTreeMap<String, u64>,
}

impl Figures {
    pub(super) fn of(meta: &IndexMeta, shard: &Shard, asked: &Asked<'_>) -> Self {
        let searcher = shard.searcher();
        let readers = searcher.segment_readers();
        let has = |metric| asked.metrics.contains(&metric);
        Self {
            docs: searcher.num_docs(),
            deleted: readers
                .iter()
                .map(|reader| u64::from(reader.num_deleted_docs()))
                .sum(),
            segments: readers.len(),
            bytes: if has("store") {
                shard.size_on_disk()
            } else {
                0
            },
            counters: shard.counters.snapshot(),
            answers: shard.answers.counts(),
            groups: shard.counters.groups.named(asked.groups),
            fielddata: if has("fielddata") {
                kept::sizes(&searcher)
            } else {
                BTreeMap::new()
            },
            completion: if asked.completion_fields.is_some() {
                completions(meta)
            } else {
                Vec::new()
            },
            files: if asked.file_sizes && has("segments") {
                shard.file_sizes()
            } else {
                BTreeMap::new()
            },
        }
    }

    /// The metrics that are `asked` for.
    pub(super) fn section(&self, asked: &Asked<'_>) -> Map<String, Value> {
        let sections = asked.metrics.iter().map(|metric| {
            let key = if *metric == "merge" { "merges" } else { metric };
            (key.to_owned(), self.metric(metric, asked))
        });
        sections.collect()
    }

    fn metric(&self, metric: &str, asked: &Asked<'_>) -> Value {
        let counters = &self.counters;
        match metric {
            "docs" => json!({"count": self.docs, "deleted": self.deleted}),
            "store" => json!({"size_in_bytes": self.bytes, "reserved_in_bytes": 0}),
            "indexing" => indexing(counters),
            "get" => got(counters),
            "search" => self.search(),
            "merge" => merges(counters),
            "refresh" => json!({
                "total": counters.refreshes.total,
                "total_time_in_millis": counters.refreshes.millis,
                "external_total": counters.refreshes.total,
                "external_total_time_in_millis": counters.refreshes.millis,
                "listeners": 0,
            }),
            "flush" => json!({
                "total": counters.commits.total,
                "periodic": 0,
                "total_time_in_millis": counters.commits.millis,
            }),
            "warmer" => json!({"current": 0, "total": 0, "total_time_in_millis": 0}),
            "query_cache" => json!({
                "memory_size_in_bytes": 0,
                "total_count": 0,
                "hit_count": 0,
                "miss_count": 0,
                "cache_size": 0,
                "cache_count": 0,
                "evictions": 0,
            }),
            "request_cache" => json!({
                "memory_size_in_bytes": self.answers.bytes,
                "evictions": self.answers.evictions,
                "hit_count": self.answers.hits,
                "miss_count": self.answers.misses,
            }),
            "fielddata" => self.fielddata(asked.fielddata_fields),
            "completion" => self.completion(asked.completion_fields),
            "segments" => self.segments(),
            "translog" => translog(counters),
            _ => json!({
                "current_as_source": 0,
                "current_as_target": 0,
                "throttle_time_in_millis": 0,
            }),
        }
    }

    fn search(&self) -> Value {
        let counters = &self.counters;
        let open = counters.scrolls.current + counters.pits.current;
        let mut all = searches(counters.queries);
        all["open_contexts"] = json!(open);
        all["query_failed"] = json!(counters.queries_failed);
        all["search_idle_reactivate_count_total"] = json!(0);
        for (name, times) in [
            ("fetch", counters.fetches),
            ("scroll", counters.scrolls),
            ("point_in_time", counters.pits),
            ("suggest", counters.suggests),
        ] {
            put(&mut all, name, times);
        }
        for (name, group) in &self.groups {
            let times = |total, took: Duration| Times {
                current: 0,
                total,
                millis: u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
            };
            let mut of_it = searches(times(group.query_total, group.query_time));
            put(
                &mut of_it,
                "fetch",
                times(group.fetch_total, group.fetch_time),
            );
            all["groups"][name] = of_it;
        }
        all
    }

    fn fielddata(&self, fields: Option<&str>) -> Value {
        let mut all = json!({
            "memory_size_in_bytes": self.fielddata.values().sum::<u64>(),
            "evictions": 0,
        });
        if let Some(fields) = fields {
            let named = self
                .fielddata
                .iter()
                .filter(|(name, _)| names(fields, name));
            let each =
                named.map(|(name, bytes)| (name.clone(), json!({"memory_size_in_bytes": bytes})));
            all["fields"] = Value::Object(each.collect());
        }
        all
    }

    /// Completions are kept in the files of the index, and in no memory of their own.
    fn completion(&self, fields: Option<&str>) -> Value {
        let mut all = json!({"size_in_bytes": 0});
        if let Some(fields) = fields {
            let named = self.completion.iter().filter(|name| names(fields, name));
            let each = named.map(|name| (name.clone(), json!({"size_in_bytes": 0})));
            all["fields"] = Value::Object(each.collect());
        }
        all
    }

    fn segments(&self) -> Value {
        let transfer = json!({"started_bytes": 0, "succeeded_bytes": 0, "failed_bytes": 0});
        let files = self.files.iter();
        let files: Map<String, Value> = files
            .map(|(ending, bytes)| {
                let kind = json!({"size_in_bytes": bytes, "description": kind_of(ending)});
                (ending.clone(), kind)
            })
            .collect();
        json!({
            "count": self.segments,
            "memory_in_bytes": 0,
            "terms_memory_in_bytes": 0,
            "stored_fields_memory_in_bytes": 0,
            "term_vectors_memory_in_bytes": 0,
            "norms_memory_in_bytes": 0,
            "points_memory_in_bytes": 0,
            "doc_values_memory_in_bytes": 0,
            "index_writer_memory_in_bytes": 0,
            "version_map_memory_in_bytes": 0,
            "fixed_bit_set_memory_in_bytes": 0,
            "max_unsafe_auto_id_timestamp": -1,
            "remote_store": {
                "upload": {
                    "total_upload_size": transfer,
                    "refresh_size_lag": {"total_bytes": 0, "max_bytes": 0},
                    "max_refresh_time_lag_in_millis": 0,
                    "total_time_spent_in_millis": 0,
                    "pressure": {"total_rejections": 0},
                },
                "download": {"total_download_size": transfer, "total_time_spent_in_millis": 0},
            },
            "segment_replication": {
                "max_bytes_behind": 0,
                "total_bytes_behind": 0,
                "max_replication_lag": 0,
            },
            "file_sizes": files,
        })
    }
}

/// The fields of `meta` with the type `completion`.
fn completions(meta: &IndexMeta) -> Vec<String> {
    let is_one = |path: &String| {
        let field = fields::lookup_in(&meta.mappings.properties, path);
        matches!(field, Some(FieldType::Completion(_)))
    };
    fields::leaves(&meta.mappings)
        .into_iter()
        .filter(is_one)
        .collect()
}

/// Whether `list`, a comma list of names and patterns, has `name`.
fn names(list: &str, name: &str) -> bool {
    list.split(',').any(|pattern| glob_matches(pattern, name))
}

/// What the files that end in `ending` hold.
fn kind_of(ending: &str) -> &'static str {
    match ending {
        "idx" => "Postings",
        "pos" => "Positions",
        "term" => "Term Dictionary",
        "store" => "Field Data",
        "fast" => "DocValues",
        "fieldnorm" => "Norms",
        "del" => "Live Documents",
        _ => "Others",
    }
}

fn indexing(counters: &Snapshot) -> Value {
    json!({
        "index_total": counters.indexed.total,
        "index_time_in_millis": counters.indexed.millis,
        "index_current": counters.indexed.current,
        "index_failed": counters.index_failed,
        "delete_total": counters.deleted.total,
        "delete_time_in_millis": counters.deleted.millis,
        "delete_current": 0,
        "noop_update_total": counters.noop_updates,
        "is_throttled": false,
        "throttle_time_in_millis": 0,
        "max_last_index_request_timestamp": counters.last_indexed,
    })
}

fn got(Snapshot { found, missing, .. }: &Snapshot) -> Value {
    let millis = found.millis + missing.millis;
    json!({
        "total": found.total + missing.total,
        "getTime": time_text(i64::try_from(millis).unwrap_or(i64::MAX)),
        "time_in_millis": millis,
        "exists_total": found.total,
        "exists_time_in_millis": found.millis,
        "missing_total": missing.total,
        "missing_time_in_millis": missing.millis,
        "current": 0,
    })
}

fn merges(Snapshot { merges, .. }: &Snapshot) -> Value {
    json!({
        "current": merges.times.current,
        "current_docs": 0,
        "current_size_in_bytes": 0,
        "total": merges.times.total,
        "total_time_in_millis": merges.times.millis,
        "total_docs": merges.docs,
        "total_size_in_bytes": merges.bytes,
        "total_stopped_time_in_millis": 0,
        "total_throttled_time_in_millis": 0,
        "total_auto_throttle_in_bytes": -1,
        "unreferenced_file_cleanups_performed": 0,
        "warmer": {
            "total_invocations_count": 0,
            "total_time_millis": 0,
            "total_failure_count": 0,
            "total_bytes_sent": 0,
            "total_bytes_received": 0,
            "total_send_time_millis": 0,
            "total_receive_time_millis": 0,
            "ongoing_count": 0,
        },
    })
}

fn translog(Snapshot { wal, .. }: &Snapshot) -> Value {
    json!({
        "operations": wal.ops,
        "size_in_bytes": wal.bytes,
        "uncommitted_operations": wal.ops,
        "uncommitted_size_in_bytes": wal.bytes,
        "earliest_last_modified_age": wal.age_ms,
        "remote_store": {"upload": {
            "total_uploads": {"started": 0, "failed": 0, "succeeded": 0},
            "total_upload_size": {"started_bytes": 0, "failed_bytes": 0, "succeeded_bytes": 0},
        }},
    })
}

/// Puts the `times` of the work `name` into `all`.
fn put(all: &mut Value, name: &str, times: Times) {
    all[format!("{name}_total")] = json!(times.total);
    all[format!("{name}_time_in_millis")] = json!(times.millis);
    all[format!("{name}_current")] = json!(times.current);
}

/// The `queries` of a shard or of a group, and nothing yet of what else a search does.
fn searches(queries: Times) -> Value {
    let mut all = json!({
        "query_failed": 0,
        "concurrent_avg_slice_count": 0.0,
        "startree_query_failed": 0,
    });
    put(&mut all, "query", queries);
    for name in [
        "concurrent_query",
        "startree_query",
        "fetch",
        "scroll",
        "point_in_time",
        "suggest",
    ] {
        put(&mut all, name, Times::default());
    }
    all
}
