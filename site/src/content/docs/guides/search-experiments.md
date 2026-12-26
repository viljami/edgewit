---
title: Search experiments
description: Keep what people search and click, turn the clicks into ratings, and compare two searches on what people really look for, with OpenSearch's User Behavior Insights and Search Relevance Workbench.
---

You change how a shop searches, and the search you try looks better. Is it better for the other nine that people type most?
Edgewit keeps what people search and click, makes ratings of it, and runs an experiment on them. The APIs are those of OpenSearch's
[User Behavior Insights](https://docs.opensearch.org/3.10/search-plugins/ubi/index/) and
[Search Relevance Workbench](https://docs.opensearch.org/3.10/search-plugins/search-relevance/using-search-relevance-workbench/), since 23.3.0.

If you have a handful of searches and rate their hits by hand, [`_rank_eval`](../measuring-a-ranking/) is the shorter way.

## Keep what people search

Make the two indices, once:

```bash
curl -X POST localhost:9200/_plugins/ubi/initialize
```

Then say in each search who searches for what:

```bash
curl localhost:9200/shop/_search -H 'content-type: application/json' -d '{
  "query": {"multi_match": {"query": "pump", "fields": ["title", "text"]}},
  "ext": {"ubi": {"user_query": "pump", "client_id": "browser-17"}}
}'
```

The search goes into `ubi_queries` with the ids of its hits, in the background. The answer has its id, a new one unless you
send your own as `query_id`:

```json
"ext": {"ubi": {"query_id": "6f0a7f0e-54a5-4d3c-8a7b-0e6a5d3f4c21"}}
```

`object_id_field` names a field of the documents to take the ids from, such as an article number. `application` and
`query_attributes`, a map of texts, are kept as they are. A search in `_msearch` is kept too, but its answer does not show the id.

## Keep what people click

Your page writes what happened next to `ubi_events`, one document for each hit that was seen (`impression`) and each that was
clicked (`click`):

```bash
curl localhost:9200/ubi_events/_doc -H 'content-type: application/json' -d '{
  "action_name": "click",
  "query_id": "6f0a7f0e-54a5-4d3c-8a7b-0e6a5d3f4c21",
  "user_query": "pump",
  "timestamp": "2026-12-26T10:00:00.000Z",
  "event_attributes": {"object": {"object_id": "6"}, "position": {"ordinal": 3}}
}'
```

`ordinal` is the place of the hit. These two indices are about people, so keep only what you need, and let a
job of yours delete the old ones.

## What people look for most

A **query set** is what an experiment searches for. Take the ten most common searches:

```bash
curl localhost:9200/_plugins/_search_relevance/query_sets -H 'content-type: application/json' -d '{
  "name": "What people search", "sampling": "topn", "querySetSize": 10
}'
```

`topn` takes the most common ones, `random` and `pptss` (the default) draw, and the more often a search was sent, the more likely it is drawn. Or
write the set yourself, with `PUT` and `"querySetQueries": [{"queryText": "pump"}, {"queryText": "valve"}]`.

## Ratings from clicks

A **judgment** says how good a document is for a search. The first hit gets clicks because it is the first, so Edgewit counts how
many more clicks a document got than others in its place:

```bash
curl -X PUT localhost:9200/_plugins/_search_relevance/judgments -H 'content-type: application/json' -d '{
  "name": "Clicks in December", "type": "UBI_JUDGMENT", "clickModel": "coec", "maxRank": 30,
  "startDate": "2026-12-01", "endDate": "2026-12-31"
}'
```

1 is what is usual in that place, 2 is twice as many. We let two thousand made-up visitors loose on a made-up shop, and `pump`
got these:

| Rating | Title |
|---|---|
| 1.868 | Delt 20 industrial pump with quick mount and long life |
| 1.750 | Hald pump 18 |
| 1.500 | Ekko 92 industrial pump with quick mount and long life |
| 1.432 | Benz 25 industrial pump with quick mount and long life |
| 1.209 | Gorm pump manual |

Ratings from somewhere else go in with `"type": "IMPORT_JUDGMENT"` and
`"judgmentRatings": [{"query": "pump", "ratings": [{"docId": "6", "rating": 3}]}]`.

### Ratings by a language model

Where few people search, there are too few clicks. A language model can rate instead. It reads each search and its hits, and gives
each a number from 0 to 1:

```bash
curl -X PUT localhost:9200/_plugins/_search_relevance/judgments -H 'content-type: application/json' -d '{
  "name": "By a model", "type": "LLM_JUDGMENT", "modelId": "chat", "size": 10,
  "querySetId": "…", "searchConfigurationList": ["…"], "contextFields": ["title", "text"]
}'
```

It needs a [model behind a connector](../models/), such as the one in [Ask a model anything](../ask-a-model/#a-model-to-ask), but whose
connector sends the messages as they come:

```json
"request_body": "{ \"model\": \"${parameters.model}\", \"messages\": ${parameters.messages} }"
```

:::caution
What is in `contextFields` goes to whoever runs the model, and without `contextFields` whole documents go there. A model on your own
machine, such as one in Ollama, keeps them at home.
:::

| Option | What it does |
|---|---|
| `size` | How many hits of each search are rated |
| `llmJudgmentRatingType` | `SCORE0_1`, the default, or `RELEVANT_IRRELEVANT` for yes or no |
| `promptTemplate` | Your own words, with `{{queryText}}` and `{{hits}}`, and `{{referenceAnswer}}` or other fields of your queries |
| `tokenLimit` | The longest prompt, 4000 tokens. More hits than fit go in several |
| `existingJudgments` | Up to 5 judgments by a model, whose ratings are taken over and not paid for again |

Models make mistakes. Correct a rating with `PUT …/judgments/{id}` and
`{"judgmentRatings": [{"query": "pump", "ratings": [{"docId": "6", "rating": 0.2}]}]}`. Documents that got no rating are listed as
`failures`, and `POST …/judgments/{id}/_retry` asks for those again.

### Is it done?

Ask for a judgment by its id, and look at its `status`: `PROCESSING`, `COMPLETED`, or `ERROR` with the reason in `metadata`.

## Two ways to search

A **search configuration** is a search as text, with `%queryText%` where the words go:

```bash
curl -X PUT localhost:9200/_plugins/_search_relevance/search_configurations \
  -H 'content-type: application/json' -d '{
  "name": "Words and kind", "index": "shop",
  "query": "{\"query\": {\"bool\": {\"must\": [{\"multi_match\": {\"query\": \"%queryText%\", \"fields\": [\"title\", \"text\"]}}], \"should\": [{\"term\": {\"kind\": {\"value\": \"%queryText%\", \"boost\": 2}}}]}}}"
}'
```

It can also be a Mustache template: `{{queryText}}`, and any other field that the queries of your set have. `searchPipeline` names a
[search pipeline](../search-pipelines/), so a search with a model in it can take part.

## Run the experiment

```bash
curl -X PUT localhost:9200/_plugins/_search_relevance/experiments -H 'content-type: application/json' -d '{
  "type": "POINTWISE_EVALUATION", "size": 10,
  "querySetId": "…", "searchConfigurationList": ["…"], "judgmentList": ["…"]
}'
```

| `type` | What it does | Needs |
|---|---|---|
| `PAIRWISE_COMPARISON` | Says how alike the hits of two searches are | two search configurations |
| `POINTWISE_EVALUATION` | Measures the hits of one search by judgments | one, and judgments |
| `HYBRID_OPTIMIZER` | Tries 82 ways to combine the two queries of a [hybrid search](../vector-search/#words-and-meaning-in-one-search) | one with a `hybrid` query of two, and judgments |

It runs in the background, four searches at a time. The numbers for each query are documents of
`search-relevance-evaluation-result`. This gives their means:

```bash
curl localhost:9200/search-relevance-evaluation-result/_search -H 'content-type: application/json' -d '{
  "size": 0, "query": {"term": {"experimentId": "…"}},
  "aggs": {"metrics": {"nested": {"path": "metrics"}, "aggs": {
    "by": {"terms": {"field": "metrics.metric"}, "aggs": {"mean": {"avg": {"field": "metrics.value"}}}}
  }}}
}'
```

In our shop, the ten most common searches:

| | Words only | Words and kind |
|---|---|---|
| NDCG@10, how close the order is to the best one | 0.35 | 0.74 |
| MRR, how high the first good hit stands | 0.19 | 0.75 |
| Recall@10, how many of the good ones are found | 0.40 | 0.97 |
| Coverage@10, how many hits have a rating | 1.00 | 0.84 |

Look at the coverage, too. Clicks only rate what people saw, so a search that finds new things shows them unrated, and
they count as not good.

A comparison says how much a change changes, before anyone rated anything: `jaccard` is the share of hits that both have, `rbo50` and
`rbo90` count the first places more. All three go from 0 to 1.

`GET …/experiments/{id}/validate` says whether the query set, the searches or the judgments have changed since.

## Every night

A search that was good in spring may be bad in autumn, because the documents have changed. Let an experiment run again each night at
three, in UTC:

```bash
curl localhost:9200/_plugins/_search_relevance/experiments/schedule -H 'content-type: application/json' -d '{
  "experimentId": "…", "cronExpression": "0 3 * * *"
}'
```

Each run is a document of `.search-relevance-scheduled-experiment-history`, and the numbers of its queries have its id as
`scheduledRunId`. An [alert](../alerting/) can watch them. The runs search as the user who made the schedule, and one runs at a time. A
run ends after `plugins.search_relevance.scheduled_experiments_timeout`, an hour unless you change it.

## The API

All paths start with `/_plugins/_search_relevance`. `{things}` is `query_sets`, `search_configurations`, `judgments` or `experiments`.

| Request | What it does |
|---|---|
| `PUT /{things}` | Writes one, or starts an experiment |
| `POST /query_sets` | Draws a query set from `ubi_queries`, or from `ubiQueriesIndex` |
| `GET /{things}` | All of them, the newest first, with `size` and `sort` in the body |
| `GET /{things}/{id}`, `DELETE /{things}/{id}` | One. What an experiment uses cannot be deleted before it |
| `GET`, `POST /{things}/_search` | A search of them |
| `PATCH /experiments/{id}` | Changes the `name` or the `description` |
| `GET /experiments/{id}/validate` | Whether what it used is the same |
| `PUT /judgments/{id}` | Corrects ratings of a model |
| `POST /judgments/{id}/_retry` | Rates again what failed |
| `POST`, `GET /experiments/schedule` | Makes a schedule, or lists them |
| `GET`, `DELETE /experiments/schedule/{id}` | The schedule of one experiment |
| `GET /stats`, `/stats/{stat}`, `/{node}/stats` | How many judgments and experiments there were |

A query set has at most `plugins.search_relevance.query_set.maximum` queries, 1000 unless you change it.
`plugins.search_relevance.workbench_enabled: false` turns the workbench off.

## Permissions

The permissions are `cluster:admin/opensearch/search_relevance/*`, in parts `queryset`, `search_configuration`, `judgment`,
`experiment` and `scheduledexperiment`, and `cluster:admin/search_relevance_stats_action`. Ratings by a model need the permission to
ask it, too. An experiment searches as the user who started it, and so do samples and judgments from clicks: whoever may not read an
index gets no numbers about it. `_plugins/ubi/initialize` takes `indices:admin/create` on the two indices.
[Users and roles](../users-and-roles/) shows how to give them.

## What is different from OpenSearch

- A judgment or an experiment that cannot be done ends with the status `ERROR`. In OpenSearch some stay `PROCESSING`.
- The words of a query are escaped, so a search for `3" pipe` works in an experiment.
- Without `object_id_field`, the ids of the hits are kept. OpenSearch keeps internal numbers there.
- How many tokens a prompt has is estimated, about four letters each. Leave some room in `tokenLimit`.
- `stats` counts on the node that you ask, since it started. OpenSearch adds up all nodes.
