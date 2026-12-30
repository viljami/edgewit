---
title: Learning to rank
description: Let a small model that you train decide the order of the hits, from features such as words in the title, sales and stock, with OpenSearch's learning to rank API.
---

The score of a search says how well the words fit. What people want at the top also depends on other things: whether the
word is in the title, how often a part is sold, whether it is in stock. You can tune boosts by hand until they clash, or let
a model learn the order from examples. The API is that of
[OpenSearch's learning to rank](https://docs.opensearch.org/3.10/search-plugins/ltr/index/), since 23.2.0.

It works in four steps. You describe **features**, each a query with a score. A search **logs** the scores of the features for
hits whose quality you know. You **train** a model on them, outside Edgewit. Then the model **ranks** the hits.

The models are small, a weight for each feature or some dozens of trees, so this runs on any device that runs Edgewit.

## Describe the features

A feature store keeps the features and the models. Make one, and put a set of features into it:

```bash
curl -X PUT localhost:9200/_ltr
curl -X PUT localhost:9200/_ltr/_featureset/parts -H 'content-type: application/json' -d '{
  "featureset": {"features": [
    {"name": "title", "params": ["words"], "template": {"match": {"title": "{{words}}"}}},
    {"name": "text", "params": ["words"], "template": {"match": {"text": "{{words}}"}}},
    {"name": "kind", "params": ["words"],
     "template": {"constant_score": {"filter": {"term": {"kind": "{{words}}"}}}}},
    {"name": "stock", "params": [],
     "template": {"constant_score": {"filter": {"term": {"stock": true}}}}},
    {"name": "sold", "params": [],
     "template": {"function_score": {"query": {"match_all": {}},
       "field_value_factor": {"field": "sold", "modifier": "ln1p"}}}}
  ]}
}'
```

`params` names what a search has to give. A feature may also be computed from others, with
`"template_language": "derived_expression"` and a template such as `"title * 2 + ln(1 + text)"`.

### A feature that is a script

Some features take a few lines of [Painless](../scripts/). This one says how many months old a part is, and halves that when its title has the words:

```bash
curl -X POST localhost:9200/_ltr/_featureset/parts/_addfeatures?merge=true -H 'content-type: application/json' -d '{
  "features": [{
    "name": "age", "params": ["today"], "template_language": "script_feature",
    "template": {
      "lang": "painless",
      "source": "double days = ChronoUnit.DAYS.between(doc[\"added\"].value, ZonedDateTime.parse(params.today)); double months = Math.max(0, days / 30); return params.feature_vector.title > 0 ? months / 2 : months"
    }
  }]
}'
```

A search then gives `"today": "2026-12-30T00:00:00Z"` next to `words`. `lang` has to be there. Besides `doc`, the script has in `params`:

| | |
|---|---|
| `feature_vector` | The scores of the features before it. The others are 0 |
| its own `params` | Those of the template. The ones that the feature takes from the search win |
| `termStats.get()` | With `"term_stat": {"fields": ["title"], "terms": "words"}` in the params of the template: a map of `df`, `idf`, `tf`, `ttf` and `tp`, each a list with a number for each word. `terms` and `fields` are lists, or the name of a parameter that has one |
| `matchCount.get()`, `uniqueTerms` | How many of these words the document has, and how many there are |
| `extra_logging.get()` | A map whose entries the log of the next step shows, and `null` when nothing is logged |

A script runs on every document that the model scores, for 1 to 2 µs each, so rank with it in a `rescore`.

A store is an index, `.ltrstore`, or `.ltrstore_shop` after `PUT /_ltr/shop`. With a store of a name, its elements are under
`/_ltr/shop/_featureset/…`, and a query needs `"store": "shop"`.

## Log their scores

Add the set to a search under a name, and ask for its log:

```bash
curl localhost:9200/shop/_search -H 'content-type: application/json' -d '{
  "size": 100,
  "query": {"bool": {
    "must": [{"multi_match": {"query": "pump", "fields": ["title", "text"]}}],
    "should": [{"sltr": {"_name": "logged", "featureset": "parts", "params": {"words": "pump"}}}]
  }},
  "ext": {"ltr_log": {"log_specs": {
    "name": "features", "named_query": "logged", "missing_as_zero": true
  }}}
}'
```

Each hit has the scores in `fields._ltrlog[0].features`, in the order of the set. Next to them you need a **judgment**: how good
this hit is for these words, say from 0 to 3. Some people ask colleagues, others count clicks.

## Train a model

This is Python with [XGBoost](https://xgboost.readthedocs.io/). `rows` are the logged scores, `labels` the judgments, and
`groups` says how many rows belong to each search:

```python
import json, numpy as np, xgboost as xgb

names = ["title", "text", "kind", "stock", "sold"]
data = xgb.DMatrix(np.array(rows), label=labels, feature_names=names)
data.set_group(groups)
model = xgb.train({"objective": "rank:ndcg", "max_depth": 3, "eta": 0.3}, data, 40)
trees = [json.loads(tree) for tree in model.get_dump(dump_format="json")]
```

Store the trees as a model of the set:

```
POST /_ltr/_featureset/parts/_createmodel
{"model": {"name": "best", "model": {"type": "model/xgboost+json", "definition": trees}}}
```

| `type` | What it is |
|---|---|
| `model/linear` | A weight for each feature: `{"title": 1.5, "sold": 0.2}` |
| `model/xgboost+json` | What `get_dump(dump_format="json")` gives, or `{"objective": "reg:logistic", "splits": […]}` |
| `model/xgboost+json+raw` | What `save_raw("json")` gives. Train with `feature_types=["float"] * 5` too, or the file has no types and is refused |
| `model/ranklib` | A file of [RankLib](https://sourceforge.net/p/lemur/wiki/RankLib/): LambdaMART, MART, random forests, Coordinate Ascent, AdaRank, RankBoost, linear regression, RankNet, LambdaRank |

`feature_normalizers` in the model puts features on another scale first, with `standard` or `min_max`. A model keeps the features
it was made with, so a later change of the set does not change it, and a model itself cannot be changed. Give the next one
another name.

## Rank with it

A model gives a score to every document, so let it sort again what an ordinary search found:

```bash
curl localhost:9200/shop/_search -H 'content-type: application/json' -d '{
  "query": {"multi_match": {"query": "pump", "fields": ["title", "text"]}},
  "rescore": {"window_size": 100, "query": {
    "query_weight": 0,
    "rescore_query": {"sltr": {"model": "best", "params": {"words": "pump"}}}
  }}
}'
```

`active_features` uses only some of the features. `_explain` and `"explain": true` show what each feature scored.
To know whether it got better, [measure the ranking](../search-experiments/) before and after.

## Features about words

Two queries score a document by what the index knows of the words:

- `match_explorer` takes a query and a `type`: `sum`, `mean`, `max`, `min` or `stddev`, then `_classic_idf`, `_raw_df`, `_raw_tf`
  or `_raw_ttf`; the places of words with `avg_raw_tp`, `max_raw_tp` and `min_raw_tp`; or `unique_terms_count`.
- `term_stat` computes an `expr` of `df`, `idf`, `tf`, `tp`, `ttf`, `matches` and `unique` for `terms` in `fields`, and takes the
  `aggr` of them, such as `max`.

The query `ltr` has a RankLib model and its features in the request itself, without a store.

## The API

| Request | What it does |
|---|---|
| `PUT`, `GET`, `DELETE /_ltr[/{store}]` | Makes a store, says whether it is there, removes it with all in it. `GET /_ltr` lists all stores |
| `PUT`, `POST`, `GET`, `DELETE /_ltr[/{store}]/_feature/{name}`, `…/_featureset/{name}` | One element. `PUT` makes a new one, `POST` replaces it |
| `PUT`, `GET`, `DELETE /_ltr[/{store}]/_model/{name}` | A model with its features. It cannot be replaced |
| `GET /_ltr[/{store}]/_feature?prefix=t` | A list of a type, with `from` and `size` |
| `POST …/_featureset/{name}/_addfeatures[/{query}]` | Adds the `features` in the body, or those of the store whose names begin with `t*`. With `merge=true` they replace those of the same name |
| `POST …/_featureset/{name}/_createmodel` | Makes a model of the set |
| `GET /_plugins/_ltr[/{node}]/stats[/{names}]` | How much is in the stores, and how many queries used them on each node |

Put `"validation": {"index": "shop", "params": {"words": "pump"}}` next to the element to have it tried on an index before it is
stored.

## Permissions

To make a store takes `indices:admin/create` on `.ltrstore` or `.ltrstore_<name>`. To read what is in it takes
`cluster:admin/ltr/featurestore/list`, to change it `cluster:admin/ltr/featurestore/data`, `cluster:admin/ltr/store/*` for the
two requests on sets, and the statistics take `cluster:admin/ltr/stats`. Whoever may search an index may rank with any model.

## What is different from OpenSearch

- `feature_vector` and `termStats.get()` are ordinary maps in Edgewit, so an unknown key gives `null` in both.
- `term_stat` counts words by shard. OpenSearch counts them by segment, so its numbers change after a merge.
- Models are read for each search, so there is no cache to clear, and `_cachestats` shows zeros.
