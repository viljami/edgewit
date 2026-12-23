# 0027. What Grafana's OpenSearch data source needs

Status: accepted. Spec §5 (aggregations, Grafana), §9 M11. Builds on ADRs 0009, 0017 and 0026.
`filters` runs in the aggregation engine since ADR 0149, on every node. Since ADR 0148 pipelines run on the finished
answer, their scripts may compare and choose, whole numbers stay whole, and `format` works.

## Context

Milestone M11 is Grafana's OpenSearch data source working against Edgewit for dashboards, Explore and alerting.
Running Grafana 13.4 with the plugin (2.34) against Edgewit and replaying every query type the plugin builds showed
what was missing: its connection check (`GET /{index}/_field_caps?fields=*`), its shard count
(`GET /{index}/_settings/index.number_of_shards?flat_settings=true`), the legacy `interval` of `date_histogram`,
`percents` as strings, `extended_stats`, the `filters` aggregation, the pipeline aggregations `derivative`,
`cumulative_sum`, `moving_avg`, `moving_fn` and `bucket_script`, and a search's `fields` and `docvalue_fields`,
which its raw data and logs views read timestamps from. Everything else it sends already worked.

## Decision

- **`_field_caps` reads the mappings.** `edgewit-core::field_caps` lists the mapped leaves (multi-fields included)
  whose dotted names match the patterns, the objects above them, and OpenSearch's metadata fields with the
  `searchable` and `aggregatable` values OpenSearch's own mappers report. Types that differ between indices list
  their indices, as OpenSearch's merge does. There is no `index_filter`: it would run a query per index for a
  feature no client we know sends, so a body is refused.
- **Pipelines run on reduced buckets.** `aggs::pipeline` computes each pipeline aggregation when a histogram or
  `terms` renders its buckets, from the bucket's metrics or a pipeline before it, with OpenSearch's gap policy and
  the arithmetic of OpenSearch's `MovingFunctions` (`aggs::moving`). The engine keeps an empty state for them, so
  shards and nodes reduce as before.
- **No Painless, an arithmetic subset.** `moving_fn` and `bucket_script` need a script. `aggs::script` parses
  numbers, `params.x`, `+ - * / %`, parentheses and `MovingFunctions.*(values, …)` calls, which is what Grafana and
  most dashboards write, and refuses anything else when the request is parsed. A real Painless would be a language
  runtime in the binary; the subset is a few hundred lines and has no unsafe edges.
- **`filters` runs like `top_hits`.** Each `filters` bucket is a search of the documents of the buckets above it,
  the filter added, with the bucket's sub-aggregations (`aggs::filters`, through `top_hits::fill`). The engine's
  slot-based collectors never see it, so no per-document query evaluation enters the hot path. Like `top_hits`, it
  needs every searched shard on one node in a cluster.
- **`fields` and `docvalue_fields` read `_source`.** `search::fetch_fields` takes each hit's values through
  `fields::extract`, the same coercions that index them, so a value shows as OpenSearch's doc values and fields API
  show it; dates render in the requested or the field's format. `docvalue_fields` sorts each field's values and
  refuses `text`, as doc values would.

## Consequences

- A `filters` aggregation costs one search per bucket and per parent bucket. Grafana puts it above the date
  histogram, so a panel with a few filters costs a few searches; under a large `terms` it would be slow.
- Scripts outside the subset, `holt` models and `format` on pipelines are 400s that name Edgewit, not silent
  differences. Integer arithmetic in Painless (`5 / 2` is 2) is double arithmetic here.
- `docvalue_fields` on a large page parses each hit's `_source`, which real doc values would avoid.
- The data source's PPL mode, `geohash_grid` and `nested` stay out of scope: they need a PPL engine and field types
  Edgewit does not have.
- The test that proves M11 starts a real Grafana in Docker in the image job (`crates/edgewit-e2e/tests/grafana`),
  so a plugin or Grafana upgrade that sends something new fails there first.
