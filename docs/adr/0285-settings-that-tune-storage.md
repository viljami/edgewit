# 0285. Settings that tune storage

Status: accepted. Spec §4 (index settings). Extends ADR 0104.

## Context

OpenSearch 3.10.1 has 210 settings for one index (`include_defaults=true`), and Edgewit refused about 160 of them as unknown. A definition copied from OpenSearch, such as one with `index.gc_deletes` or `index.merge.policy.max_merged_segment`, failed as a whole. Most of the 160 tune how OpenSearch writes, merges, caches or recovers files that Edgewit does not have.

## Decision

- (Since ADR 0466 `requests.cache.enable` has its effect.) **62 settings are checked, kept and shown, and change nothing**: those under `merge.`, `translog.` (but for the two of ADR 0104), `store.`, `merge_on_flush.`, `soft_deletes.`, `optimize_doc_id_lookup.`, `search.concurrent` and `search.idle.`, the caches (`queries.cache.enabled`, `requests.cache.enable`, `fielddata.cache`) and single ones such as `gc_deletes`, `shard.check_on_startup` and `compound_format`. The rule of ADR 0104 stays: none of them can change what a request answers.
- **One table** (`settings/storage.rs`) has each with its kind of value, its bounds and its default. Values are read as OpenSearch reads them, with its errors and their causes.
- **They change when they do there**: 14 only while the index is closed, `format` and `soft_deletes.enabled` never.
- **Sizes have one reader**, `units::byte_size`: `5g`, `5 MB` and `-1` are sizes, `1.5gb` is refused as in OpenSearch.
- **`include_defaults=true` shows their defaults**, but for the three that depend on OpenSearch's processors: `merge.scheduler.max_merge_count`, `merge.scheduler.max_thread_count` and `search.concurrent.max_slice_count`.
- **Settings that change answers stay refused by name** until they work: `query_string.lenient`, `analyze.max_token_count` and others.

## How it was compared

Both servers got 46 values for each setting, some 2,900 in all, when an index is made, and each setting on an open and a closed index. 364 of the values, one for each kind of error, are in `settings/storage/tests/values.json`, which Edgewit's own tests and the compat tests read.

## Consequences

- Templates and definitions that tune storage apply as they are.
- An older release ignores the settings of an index that has them, as those of ADR 0104.
- **Documented divergences.** `merge.scheduler.max_merge_count` below the number of merge threads is accepted: OpenSearch's limit depends on its processors. `codec.compression_level` stays unknown: no codec of Edgewit or of OpenSearch without plugins takes it. `soft_deletes.enabled: false` and what Lucene refuses (`merge.policy.floor_segment: 0`) are refused in a component template already, where OpenSearch waits for the index. An empty `store.type` is refused, where OpenSearch 3.10.1 accepts the index and does not start its shards.
