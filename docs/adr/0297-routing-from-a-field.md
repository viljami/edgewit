# 0297. A routing made from a field

Status: accepted. Spec §4 (ingest pipelines, search pipelines). Follows ADR 0042, 0097 (routing) and 0228.

## Context

A document with a `_routing` lives on the shard of that value, and a search with the same `routing` asks only that shard. Until now
the application had to send both. OpenSearch has three pairs of processors that do it: one in the ingest pipeline that makes the
value from a field, one in the search pipeline that makes it from the query.

## Decision

- **The routing values are OpenSearch's to the byte.** `hierarchical_routing` hashes the first segments of a path with MurmurHash3 and
  takes the first half without its sign; `acl_routing` writes all 128 bits in URL-safe Base64; `temporal_routing` writes `2026-12-26T06`,
  `2026-12-26`, `2026-W52` or `2026-12`, or the hash of it. So documents moved here with their `_routing`, and applications that compute
  it themselves, stay on the right shard. `ingest/routing.rs` makes the values for both sides, so they cannot drift apart.
- **A search processor leaves a routing beside the body.** The state that processors hand on (`original_size` until now) has a field for
  it. It starts as the `routing` of the URL or of the header in a `_msearch`, and what is in it at the end picks the shards: in a
  cluster, in a scroll and on one node, by the code that a `routing` in the URL takes.
- **The query is read as JSON,** before it is parsed for good, with the reach of OpenSearch's visitor: into `bool`, `constant_score`,
  `nested`, `function_score`, `dis_max` and `hybrid`, and one step into `boosting` and `span_multi`.
- **OpenSearch's rules stay where they can hide a hit:** `acl_routing_search` reads `must_not` too, a range with one end reaches one
  shard, and a range over more than 100 stretches of time the shards of the first 100. The guide says so.
- **`split_to_fields`** splits as `split` does and gives each part a field.

## Checked

One list of 240 cases made on OpenSearch 3.10.1: 160 documents through an ingest processor and 80 searches on seven shards, where a
`global` aggregation counts which documents the reached shards hold. Unit tests and compat tests run the same list.

`split` was wrong for a text of nothing but separators: `","` is an empty list in Java and was a list with one empty text.

## Consequences

**Documented divergences:**

- A `path_separator` of `$` or `\` works when it is repeated. OpenSearch puts it into a Java replacement, where both have a meaning, and
  the document fails.
- A time that the format cannot read fails with OpenSearch's error, without the character that Java stopped at.
- A `separator` that is no regular expression is refused when the pipeline is stored, as for `split`; in OpenSearch each document fails.
- A name in `target_fields` that is no text is refused when the pipeline is stored.
