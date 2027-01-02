---
title: Search pipelines
description: Change every search of an index on the server. Add a filter, rename fields, or show one hit for each value, without a new release of the application that searches.
---

A search pipeline sits between an application and its indices. It changes a search before it runs, and the answer before it is
sent. Edgewit has OpenSearch's pipelines with 19 of its processors.

## Hide what is discontinued

A shop marks products it no longer sells. Three applications search the index, and none of them knows the mark. One pipeline
teaches all three:

```sh
curl -X PUT 'localhost:9200/_search/pipeline/on-sale' -H 'Content-Type: application/json' -d '{
  "request_processors": [
    { "filter_query": { "query": { "term": { "discontinued": false } } } }
  ],
  "response_processors": [
    { "rename_field": { "field": "sku", "target_field": "article", "ignore_missing": true } }
  ]
}'

curl 'localhost:9200/products/_search?search_pipeline=on-sale&q=lamp'
```

The answer has only products on sale, with the scores they had before, and their `sku` is called `article`.

Make it the default, and nobody has to name it:

```sh
curl -X PUT 'localhost:9200/products/_settings' -H 'Content-Type: application/json' -d '{
  "index.search.default_pipeline": "on-sale"
}'
```

`?search_pipeline=_none` still searches everything. A pipeline is a convenience and no lock: to keep documents from someone, use
[a role](../users-and-roles/).

## One hit for each brand

`collapse` keeps the best hit of each value, so ten hits of two brands leave two. `oversample` fetches more hits first, and
`truncate_hits` cuts the answer to the size that was asked for:

```sh
curl -X PUT 'localhost:9200/_search/pipeline/brands' -H 'Content-Type: application/json' -d '{
  "request_processors": [ { "oversample": { "sample_factor": 5 } } ],
  "response_processors": [ { "collapse": { "field": "brand" } }, { "truncate_hits": {} } ]
}'
```

A search with `"size": 10` now reads 50 hits and shows at most 10, each of another brand.

## Let a script decide

`filter_query` does the same to every search. A [script](../scripts/) looks at the search first (37.0.0). This one never shows more than 50 hits, and counts no
further than 1,000:

```sh
curl -X PUT 'localhost:9200/_search/pipeline/modest' -H 'Content-Type: application/json' -d '{
  "request_processors": [ { "script": {
    "source": "if (ctx._source.size > params.most) { ctx._source.size = params.most } ctx._source.track_total_hits = 1000",
    "params": { "most": 50 }
  } } ]
}'

curl 'localhost:9200/products/_search?search_pipeline=modest&size=500'
```

`ctx._source` has ten options: `from`, `size`, `explain`, `version`, `seq_no_primary_term`, `track_scores`, `track_total_hits`, `min_score`, `terminate_after` and
`profile`. `size` and `from` are -1 when the search leaves them out, and `min_score` takes a `float`: `0.5f`. The query is out of reach; change it with `filter_query` or `ml_inference`.

`ctx.request_context` keeps values for the processors after the script. `oversample` puts the `size` of the search there, as `original_size`, and `truncate_hits` cuts the
answer to it.

## Let the pipeline finish the query

A `template` query has places for what the pipeline keeps in `request_context` (since 37.2.0). Here the pipeline knows which season the shop sells, and no application has to:

```sh
curl -X PUT 'localhost:9200/_search/pipeline/season' -H 'Content-Type: application/json' -d '{
  "request_processors": [ { "script": {
    "source": "ctx.request_context.put(\"season\", params.now)", "params": { "now": "winter" }
  } } ]
}'
curl 'localhost:9200/products/_search?search_pipeline=season' -H 'Content-Type: application/json' -d '{
  "query": { "bool": {
    "must": { "match": { "name": "jacket" } },
    "filter": { "template": { "term": { "season": "${season}" } } }
  } }
}'
```

`"${season}"` is a whole text in quotes, and what takes its place can be a number, a list or an object: `{"terms": {"season": "${seasons}"}}` takes a list. [`ml_inference`](../ask-a-model/)
fills places too, under the names in its `output_map`. A place that nothing fills is a 400. Without a pipeline that keeps values, the text stays as it is.

## Join the scores of a `hybrid`

A [`hybrid` query](../vector-search/#words-and-meaning-in-one-search) finds hits by words and by meaning. Their scores have
different scales, so a pipeline makes them comparable first (since 22.5.0):

```sh
curl -X PUT 'localhost:9200/_search/pipeline/joined' -H 'Content-Type: application/json' -d '{
  "phase_results_processors": [ { "normalization-processor": {
    "normalization": { "technique": "min_max" },
    "combination": { "technique": "arithmetic_mean", "parameters": { "weights": [0.3, 0.7] } }
  } } ]
}'
```

| `normalization` | A score becomes |
|---|---|
| `min_max` (default) | Its place between the worst and the best of its query, 0.001 to 1. `lower_bounds` and `upper_bounds` set the ends yourself |
| `l2` | Its share of the length of all scores of its query |
| `z_score` | How many standard deviations it is above the mean. Joined by `arithmetic_mean` alone |
| `rrf` | 1 / (`rank_constant` + rank), with 60 as the constant |

`combination` joins them by `arithmetic_mean` (default), `geometric_mean` or `harmonic_mean`. A hit that one query misses has 0
there: that lowers the arithmetic mean, and the other two leave it out.

When only the order of each query counts, take `score-ranker-processor`. It adds up 1 / (60 + rank), so no scale matters:

```json
{ "phase_results_processors": [ { "score-ranker-processor": { "combination": { "technique": "rrf" } } } ] }
```

Without a pipeline, a `hybrid` is joined by `min_max` and `arithmetic_mean`, every query counting the same.

### Why is this hit first?

Add `hybrid_score_explanation`, and a search with `"explain": true` shows how each score came to be (since 37.3.0):

```json
{
  "phase_results_processors": [ { "normalization-processor": { "combination": {
    "technique": "arithmetic_mean", "parameters": { "weights": [0.3, 0.7] }
  } } } ],
  "response_processors": [ { "hybrid_score_explanation": {} } ]
}
```

Read `_explanation` from the outside in. This hit was the best of the first query and only fair in the second:

```text
0.65   arithmetic_mean, weights [0.3, 0.7] combination of:
  1.0    min_max normalization of:
    2.31   weight(name:jacket in 4) [PerFieldSimilarity], result of:
  0.5    min_max normalization of:
    0.62   …
```

A query that did not find the hit is left out. Without the processor, `_explanation` has the scores of the queries alone, as they were before they were joined.

## Ask only the shards that know

An [ingest pipeline](../ingestion/#documents-that-belong-together-on-one-shard) can put all files of one customer on one shard. The
processor of the same name finds the customer in the query, and the search skips the other shards (since 22.6.0):

```sh
curl -X PUT 'localhost:9200/_search/pipeline/files' -H 'Content-Type: application/json' -d '{
  "request_processors": [ { "hierarchical_routing_search": { "path_field": "path", "anchor_depth": 1 } } ]
}'

curl 'localhost:9200/files/_search?search_pipeline=files' -H 'Content-Type: application/json' -d '{
  "query": { "prefix": { "path": "/acme/finance/" } }
}'
```

`_shards.total` in the answer is 1, whatever the number of shards.

| Processor | Reads | From |
|---|---|---|
| `hierarchical_routing_search` | `path_field` | `term`, `terms`, `prefix`, and a `wildcard` up to its first `*` or `?` |
| `acl_routing_search` | `acl_field` | `term` and `terms` |
| `temporal_routing_search` | `timestamp_field` | `range`, up to 100 hours, days, weeks or months |

Give each the options of its ingest processor: another `anchor_depth` looks on another shard. A query that names no value searches
all shards, and so does a `range` with `now`.

Three rules are OpenSearch's, and each can hide a hit:

- **`acl_routing_search` reads every clause,** `should` and `must_not` too. `must_not: {"term": {"team": "sales"}}` searches only the
  shard of `sales`. Leave the processor out of searches that exclude a team. The other two read only clauses that a hit must match.
- **A prefix must reach past the anchor.** With `anchor_depth: 2`, `/acme/` looks on the shard of `/acme` and misses that of
  `/acme/finance`.
- **A `range` with one end searches one shard,** that of the end it has. Give both.

A `routing` in the URL wins, except over `acl_routing_search`.

## The processors

| Before the search | |
|---|---|
| `filter_query` | Finds only what its `query` finds too. Scores stay |
| `script` | Has [a script](#let-a-script-decide) read and set options of the search (37.0.0) |
| `oversample` | Asks for `sample_factor` times as many hits, rounded up |
| `hierarchical_routing_search`, `acl_routing_search`, `temporal_routing_search` | [Search only the shards](#ask-only-the-shards-that-know) of what the query asks for |
| `neural_query_enricher` | Names the model for [`neural` queries](../semantic-search/#leave-the-model-out-of-the-query) and [`neural_sparse` queries](../sparse-search/) that do not: `default_model_id`, or for each field in `neural_field_default_id` (22.7.0) |
| `neural_sparse_two_phase_processor` | Finds hits by the strong words of a `neural_sparse` query and [scores only the best by all](../sparse-search/#two-phases) (22.9.0) |
| `ml_inference` | Has [a model change or write the search](../ask-a-model/#before-a-search) (22.10.0) |

| Between the shards and the answer | |
|---|---|
| `normalization-processor` | Makes the scores of a `hybrid` comparable and joins them |
| `score-ranker-processor` | Joins the hits of a `hybrid` by their ranks |

| On the answer | |
|---|---|
| `hybrid_score_explanation` | Shows [how the score of a `hybrid`](#why-is-this-hit-first) came to be (37.3.0) |
| `rename_field` | Shows `field` as `target_field`. A search whose hits lack the field fails, unless `ignore_missing` is `true` |
| `truncate_hits` | Keeps the first `target_size` hits; without it, as many as were asked for before `oversample` |
| `collapse` | Keeps the first hit for each value of `field` |
| `sort` | Puts the list in `field` in order: `"order": "asc"` or `"desc"` |
| `rerank` | Sorts the hits by the scores of [a model that reads them](../reranking/), or by a number that they have (22.7.0) |
| `ml_inference` | Shows with the hits [what a model says of them](../ask-a-model/#after-a-search) (22.10.0) |
| `retrieval_augmented_generation` | Has a model [answer a question out of the hits](../answers-from-documents/) (23.5.0) |
| `split` | Cuts the text in `field` into a list, at each match of the regular expression `separator` |

`sort` and `split` write to `target_field` when it is given. All but `rerank`, `ml_inference` and `retrieval_augmented_generation` change `_source` and `fields`, and read a field by its whole
name: `address.city` inside an object is not reached.

Each processor takes a `tag`, a `description`, and `ignore_failure`: `true` goes on without the processor when it fails.

## Which pipeline runs

The first of these that a search has:

1. `search_pipeline` in the URL
2. `search_pipeline` in the body: a name, or a whole pipeline as an object
3. `index.search.default_pipeline` of its indices. Indices with different ones have none

Try a pipeline in the body before you store it:

```sh
curl 'localhost:9200/products/_search' -H 'Content-Type: application/json' -d '{
  "search_pipeline": { "response_processors": [ { "split": { "field": "tags", "separator": ", *" } } ] }
}'
```

## See what each processor did

`verbose_pipeline=true` in the URL or the body shows every step of one search (since 37.3.0):

```sh
curl 'localhost:9200/products/_search?search_pipeline=brands&verbose_pipeline=true&size=2&filter_path=processor_results'
```

`processor_results` has one entry for each processor, in the order they ran:

| Field | |
|---|---|
| `processor_name`, `tag` | Which one it was |
| `status`, `error` | `success`, or `fail` and why |
| `duration_millis` | How long it took |
| `input_data`, `output_data` | The search before and after a request processor, the hits before and after a response processor |

A processor that fails does not end such a search, so one request shows all that is wrong. Processors that join the scores of a `hybrid` are not listed. Without a pipeline to
show, the search is a 400.

Over all searches, `GET /_nodes/stats/search_pipeline` counts for each node how often every stored pipeline and each of its processors ran, how often they failed, and how long they took. The
counts start at 0 when the server starts.

## Questions instead of queries

`agentic_query_translator` has an agent write the search, and `agentic_context` shows how it came to it (since 37.4.0): [Ask in your own words](../agentic-search/).

## Pipelines elsewhere

In a `_msearch`, each search has its own, in its body. In a [search template](../search-templates/), `search_pipeline` goes next to
`id`. A scroll runs the pipeline on its first page.

## Who may do what

`cluster:admin/search/pipeline/put`, `get` and `delete` on the cluster. A search needs no permission for the pipeline it names, and
the pipeline sees only what the caller may see.

## Limits

- **In a cluster,** upgrade every node before you store a pipeline.
