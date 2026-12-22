# 0096. `slice`

Status: accepted. Spec §5 (scroll and point in time). Milestone C14 of the clustering plan ("reads without
refusals"), part 3c. Lifts the refusal of `slice` (ADR 0034).

## Context

A client reads a large scroll or point in time in parallel by splitting it into `max` slices and reading slice `id`
of each in its own request. OpenSearch's `SliceBuilder` decides, on each shard, what the shard holds of a slice: with
fewer slices than shards a shard is in one slice whole; with at least as many slices, each slice is on one shard and a
shard with several splits its documents by a hash of `_id` (`TermsSliceQuery`, murmur3 of the indexed `_id` bytes) or
of a numeric `field` (`DocValuesSliceQuery`, HPPC's `BitMixer`). Edgewit refused `slice` as an unknown key.

## Decision

- **The same slices as OpenSearch.** Each shard applies OpenSearch's rule with its own number and its index's
  `number_of_shards`, and splits its documents with the same hashes over the same bytes: the `_id` encoded as
  OpenSearch indexes it (`Uid.encodeId`: digits packed, URL-safe base64 decoded, anything else as UTF-8), a whole
  number as itself and a floating one as its sortable bits. The compat tests check every document's slice against
  OpenSearch 3.10.1.
- **`field`** may name a numeric or date field; any other field is refused as OpenSearch refuses it ("field x not
  found", "cannot load numeric doc values on x"). Parse errors (`id`, `max`, unknown keys) are OpenSearch's.
- **Only in a scroll or point in time:** any other search with `slice` fails as in OpenSearch, with a 500
  `search_exception` on the index's shards.
- The slice is a filter added to the shard's query, so it works wherever the shard is searched: on one node, and on
  every node of a cluster (ADR 0094, ADR 0095).

## Consequences

- Parallel exports (Logstash, Spark connectors, reindex scripts) read a scroll or point in time slice by slice, on a
  single node or a cluster.
- A shard split into several slices hashes every `_id` of its segments (or reads every document's value) once per
  search, as OpenSearch does.
