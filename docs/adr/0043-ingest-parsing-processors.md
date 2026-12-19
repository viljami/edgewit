# 0043. Ingest processors that parse text

Status: accepted. Spec §5. Follows ADR 0042.

## Context

Milestone 1 of ingest pipelines (ADR 0042, 3.3.0) ran the plain field processors and refused the rest. Log pipelines
written for OpenSearch mostly start by parsing a raw line: `grok` and `dissect` split it into fields, `kv` and `csv`
read key-value and delimited text, `html_strip` removes markup, `date_index_name` sends a document to a daily or
monthly index, and `fingerprint` and `community_id` derive ids for deduplication and network flows. `_reindex` with
`dest.pipeline` runs a pipeline over documents already stored. Until 3.4 Edgewit refused all of these.
<https://docs.opensearch.org/3.10/ingest-pipelines/processors/index-processors/>

## Decision

Milestone 2 (3.4.0) adds:

- **`grok`** with OpenSearch's 312 built-in patterns, copied from `opensearch-grok` 3.10.1 (Apache 2.0, see
  `crates/edgewit-core/src/ingest/grok/patterns/NOTICE`), `pattern_definitions`, `trace_match`, the `int`, `long`,
  `float`, `double` and `boolean` conversions, and OpenSearch's errors for unknown and circular patterns. Grok
  expressions are Oniguruma syntax; Edgewit rewrites them for `fancy-regex` (named groups, the ASCII classes `\d`,
  `\w`, `\s` and `\h` as Joni reads them, `\Z`, the `m` flag, `?*`) and checks that every built-in pattern compiles.
- **`GET /_ingest/processor/grok`**, which lists the built-in patterns, with the permission
  `cluster:admin/ingest/processor/grok/get`.
- **`dissect`**, a port of OpenSearch's `DissectParser`: the `+`, `/n`, `?`, `*`, `&` and `->` modifiers,
  `append_separator`, and its exception messages.
- **`kv`** (`field_split` and `value_split` as Java regular expressions, `include_keys`, `exclude_keys`, `prefix`,
  `trim_key`, `trim_value`, `strip_brackets`), **`csv`** (OpenSearch's quote state machine, `trim`, `empty_value`),
  and **`html_strip`**, which follows Lucene's `HTMLStripCharFilter`: block tags become a newline, inline tags,
  comments, `<script>` and `<style>` content are removed, and HTML 4 entities are decoded.
- **`fingerprint`** (`MD5`, `SHA-1`, `SHA-256` and `SHA3-256`, each `@2.16.0`, hashing the same bytes as OpenSearch)
  and **`community_id`** (Community ID v1 for TCP, UDP, SCTP, ICMP and ICMPv6, with `seed`).
- **`date_index_name`**, which sets `_index` to a date-math name such as `<logs-{2026-12-19||/M{yyyy-MM-dd|UTC}}>`.
  Edgewit resolves date math in an `_index` the first pipeline sets, before it looks up that index's final pipeline,
  as OpenSearch does.
- **`dest.pipeline` in `_reindex`**: every copy runs the pipeline. A copy the pipeline drops counts as `updated`, as
  OpenSearch counts it. On a single node `_reindex` now also runs the destination's `index.default_pipeline` and
  `index.final_pipeline`, as it already did in a cluster.

## Consequences

- **Documented divergences.** Edgewit's regular expressions are `fancy-regex`, not Joni: rare Oniguruma syntax (such
  as `\D` inside a class, POSIX classes on non-ASCII text, or case folding beyond ASCII) may match differently.
  `html_strip` follows Lucene on well-formed markup; on broken markup it may keep or drop different characters. `GET
  /_ingest/processor/grok` always lists the patterns sorted, so `s` changes nothing. A write that `date_index_name`
  sends to a missing index fails with 404, because Edgewit never creates an index on write (spec §5): create each
  dated index ahead of its first document.
- **Still refused:** a pipeline that changes `_index` or `_id` in a cluster (so `date_index_name` in a cluster),
  because the document was routed before its pipeline ran; `script`, `if`, and the processors that need data
  Edgewit does not ship (`geoip`, `user_agent`, `ip2geo`, the ML processors).
- Log pipelines written for OpenSearch that parse with `grok` or `dissect` and use no scripts now run unchanged.
