---
title: Learn from rows of numbers
description: Put documents in groups with k-means, foretell a number or a label with a regression, find unusual rows with a forest, and ask which groups are behind a change, with the API of OpenSearch's ML Commons plugin and in PPL.
---

These algorithms learn from the numbers in your documents (34.1.0), with the API of OpenSearch's ML Commons plugin:

| Algorithm | Question | Example |
|---|---|---|
| `kmeans` | Which rows belong together? | Requests by time and size |
| `linear_regression` | Which number belongs to this row? | The memory that a job of this size will use |
| `logistic_regression` | Which label belongs to this row? | Whether a machine with these readings is `ok` or `worn` |
| `batch_rcf` | Which rows are unlike the others? | A request with an odd mix of time and size |
| `fit_rcf` | When did a number leave its habits? | Heating that runs at night |
| `rcf_summarize` | Which rows belong together, and in how many groups? | The same as `kmeans`, when you don't know the number |

Two more answer at once and [keep nothing](#find-the-groups-behind-a-change): `anomaly_localization` names the groups behind a change, and
`local_sample_calculator` adds a list of numbers. [PPL](#learn-inside-a-query) has k-means and the forests as commands.

## Put documents in groups

```sh
curl -X POST localhost:9200/requests/_bulk?refresh=true -H 'Content-Type: application/x-ndjson' -d '{"index":{}}
{"path": "/health", "ms": 2, "kb": 1}
{"index":{}}
{"path": "/health", "ms": 3, "kb": 1}
{"index":{}}
{"path": "/report", "ms": 870, "kb": 420}
{"index":{}}
{"path": "/report", "ms": 910, "kb": 390}
'

curl -X POST localhost:9200/_plugins/_ml/_train_predict/kmeans -H 'Content-Type: application/json' -d '{
  "parameters": {"centroids": 2, "iterations": 10, "distance_type": "EUCLIDEAN"},
  "input_query": {"_source": ["ms", "kb"], "size": 10000},
  "input_index": ["requests"]
}'
```

```json
{
  "status": "COMPLETED",
  "prediction_result": {
    "column_metas": [{"name": "ClusterID", "column_type": "INTEGER"}],
    "rows": [
      {"values": [{"column_type": "INTEGER", "value": 0}]},
      {"values": [{"column_type": "INTEGER", "value": 0}]},
      {"values": [{"column_type": "INTEGER", "value": 1}]},
      {"values": [{"column_type": "INTEGER", "value": 1}]}
    ]
  }
}
```

The rows of the answer are in the order of the hits, so give the search a `sort` when you want to match them up.

`input_query` is the body of a search. Three things matter in it:

- **`_source`** names the fields to learn from. Every document needs all of them, and each has to be a number: a text, a list or a
  missing field is an error. Whole numbers and fractions do not mix in one field either: `2` beside `2.5` is refused, `2.0` is not.
- **`size`** says how many documents are read. Without it a search finds 10.
- **`query`** picks the documents, as in any search.

| Parameter | Default | |
|---|---|---|
| `centroids` | 2 | How many groups there are |
| `iterations` | 10 | How often the centres move at most |
| `distance_type` | `EUCLIDEAN` | What "near" means: also `COSINE`, for directions, and `L1`, the sum of the differences |

A field whose numbers are a thousand times larger than those of another decides alone which rows are near. Bring them to a
similar scale first, for example in the program that writes them.

## Keep what was learned

`_train` takes the same body and keeps a model:

```sh
curl -X POST localhost:9200/_plugins/_ml/_train/kmeans -H 'Content-Type: application/json' -d '{
  "parameters": {"centroids": 2},
  "input_query": {"_source": ["ms", "kb"], "size": 10000},
  "input_index": ["requests"]
}'
```

```json
{"model_id": "mZ4kXpsBq0dYJ2sW1c7u", "status": "COMPLETED"}
```

Ask it about rows that it has not seen. They can come from a search again, or be in the request:

```sh
curl -X POST localhost:9200/_plugins/_ml/_predict/kmeans/mZ4kXpsBq0dYJ2sW1c7u -H 'Content-Type: application/json' -d '{
  "input_data": {
    "column_metas": [{"name": "ms", "column_type": "INTEGER"}, {"name": "kb", "column_type": "INTEGER"}],
    "rows": [{"values": [{"column_type": "INTEGER", "value": 700}, {"column_type": "INTEGER", "value": 300}]}]
  }
}'
```

With `_train/kmeans?async=true` the answer comes at once and has a `task_id`. `GET /_plugins/_ml/tasks/{task_id}` names the model when
it is done, or says why it failed. `GET` and `DELETE /_plugins/_ml/models/{model_id}` show and remove a model.

## Foretell a number or a label

A regression learns how the other columns lead to one of them, the `target`. This one learns how long a report takes from its size:

```sh
curl -X POST localhost:9200/_plugins/_ml/_train/linear_regression -H 'Content-Type: application/json' -d '{
  "parameters": {"target": "ms"},
  "input_query": {"_source": ["ms", "kb"], "size": 10000},
  "input_index": ["requests"]
}'
```

Ask the model with rows that have the other columns. The answer has a column `ms` with what the model expects.

`logistic_regression` is trained the same way with a `target` that is a text, such as `"level"`. Its answer has a column `result` with
one of the texts that it has seen.

Both begin with weights of 0 and go through the rows many times, a small step for each. These parameters change how:

| Parameter | `linear_regression` | `logistic_regression` | |
|---|---|---|---|
| `epochs` | 1000 | 5 | How often every row is looked at |
| `learning_rate` | 0.01 | 1.0 | How large the steps are |
| `optimiser` | `ADA_GRAD` | `ADA_GRAD` | How the steps change: also `SIMPLE_SGD`, `LINEAR_DECAY_SGD`, `SQRT_DECAY_SGD`, `ADA_DELTA`, `ADAM`, `RMS_PROP` |
| `objective` | `SQUARED_LOSS` | `LOGMULTICLASS` | What counts as wrong: also `ABSOLUTE_LOSS` and `HUBER`, or `HINGE` |
| `batch_size` | 1 | 1 | How many rows make a step |
| `seed` | 12345 | 12345 | The order of the rows |

`epsilon`, `momentum_type`, `momentum_factor`, `beta1`, `beta2` and `decay_rate` belong to some of the optimisers. The same rows and
parameters give the model that OpenSearch learns from them.

With 1000 epochs of steps that get shorter, a model for large numbers stops far from the truth: in the first step a weight moves by
0.01. Raise `learning_rate` to 1 or more for a target in the hundreds, and compare a few answers with rows that you know.

## Find unusual rows

A random cut forest cuts the rows apart at random. A row that is alone after few cuts is unlike the others.

`batch_rcf` looks at each row by itself, in no order:

```sh
curl -X POST localhost:9200/_plugins/_ml/_train_predict/batch_rcf -H 'Content-Type: application/json' -d '{
  "parameters": {"anomaly_score_threshold": 1.5},
  "input_query": {"_source": ["ms", "kb"], "size": 10000},
  "input_index": ["requests"]
}'
```

Each row gets a `score`, and `anomalous` is `true` above the threshold. The first rows have a score of 0, because the forest has nothing yet to
compare them with.

`fit_rcf` looks at rows in time. Give it one field with the time, such as `2026-12-01 14:00:00`, and sort the search by it:

```sh
curl -X POST localhost:9200/_plugins/_ml/_train_predict/fit_rcf -H 'Content-Type: application/json' -d '{
  "parameters": {"time_field": "time"},
  "input_query": {"_source": ["time", "kwh"], "size": 10000, "sort": [{"time": "asc"}]},
  "input_index": ["meter"]
}'
```

Each row gets a `score` and an `anomaly_grade`: 0 for a usual one, up to 1 for the most unusual. It knows a rhythm, so a warm
afternoon is usual and the same number at night is not.

| Parameter | Default | |
|---|---|---|
| `number_of_trees` | 30 | More trees, steadier scores. Times `sample_size` it is at most 65,535 |
| `sample_size` | 256 | How many rows a tree remembers |
| `output_after` | 32 | How many rows come before the first score |
| `training_data_size` | all | `batch_rcf`: how many of the rows are learned |
| `anomaly_score_threshold` | 1.0 | `batch_rcf`: the score above which a row is `anomalous` |
| `shingle_size` | 8 | `fit_rcf`: how many rows in a row are one picture |
| `time_decay` | 0.0001 | `fit_rcf`: how fast old rows are forgotten |
| `anomaly_rate` | 0.005 | `fit_rcf`: how many of the rows you expect to be unusual |
| `time_field`, `date_format`, `time_zone` | `timestamp`, `yyyy-MM-dd HH:mm:ss`, `UTC` | `fit_rcf`: the time, and how to read it. Without `time_field`, milliseconds or a text in `timestamp` |

[Anomaly detection](../anomaly-detection/) watches an index with such forests around the clock. These requests look at rows once.

`rcf_summarize` puts rows in groups as `kmeans` does, and finds the number of groups itself: at most `max_k` (10, below 100), starting from
`initial_k`. `distance_type` is `L2` or `L1`.

## Learn inside a query

In [PPL](../ppl/), the rows are what the commands before made of the index. These are the hours in which a floor of a building used
energy as it never had:

```text
source=power
  | stats sum(kwh) as kwh by span(time, 1h) as t, floor
  | ad time_field='t' category_field='floor'
  | where anomaly_grade > 0
  | fields t, floor, kwh, anomaly_grade
```

| `t` | `floor` | `kwh` | `anomaly_grade` |
|---|---|---|---|
| 2026-12-12 03:00:00 | 2 | 9.75 | 1.0 |
| 2026-12-14 07:00:00 | 2 | 12.0 | 0.1875 |

- **`kmeans`** takes `centroids`, `iterations` and `distance_type`, and adds `ClusterID`.
- **`ad`** with a `time_field` is `fit_rcf`, and `batch_rcf` without one. It takes the parameters above, and a `category_field`: each of its values gets
  a forest of its own.
- **`ml action='train' algorithm='kmeans' centroids=3`** keeps a model and answers its `model_id`, and
  **`ml action='predict' algorithm='kmeans' modelid='…'`** asks it. The action `trainandpredict` does both at once, and the algorithm `rcf` is that of `ad`.

All columns have to be numbers, except the time and the category: choose them with `fields`. Rows with an empty column are left out.

## Find the groups behind a change

A sum went up. `_execute/anomaly_localization` tells which floors and devices it comes from, here since December 13:

```sh
curl -X POST localhost:9200/_plugins/_ml/_execute/anomaly_localization -H 'Content-Type: application/json' -d '{
  "index_name": "power",
  "attribute_field_names": ["floor", "device"],
  "aggregations": [{"energy": {"sum": {"field": "kwh"}}}],
  "time_field_name": "time",
  "start_time": 1796083200000,
  "end_time": 1797292800000,
  "anomaly_start_time": 1797120000000,
  "min_time_interval": 86400000,
  "num_outputs": 1
}'
```

It compares the first day with each day since. The second day of the answer:

```json
{
  "start_time": 1797120000000,
  "end_time": 1797206400000,
  "overall_aggregate_value": 415.65,
  "entities": [
    {"key": ["2", "heating"], "base_value": 64.43, "new_value": 225.0, "contribution_value": 160.57}
  ]
}
```

- **`aggregations`** has one or more metrics that give one number each, such as `sum`, `avg` or `value_count`.
- **`min_time_interval`** is the shortest stretch of time to compare, in milliseconds. The time is cut into at most 8 stretches.
- **Without `anomaly_start_time`** every stretch that differs from the first by more than 1% is explained.
- **`num_outputs`** says how many groups are shown for each stretch, from 1 to 10,000.
- **`filter_query`** picks the documents, as in a search.

`_execute/local_sample_calculator` with `{"operation": "sum", "input_data": [1, 2.5, 3]}` answers `{"result": 6.5}`. It also knows `max` and `min`.

## Who may

`cluster:admin/opensearch/ml/train`, `…/trainAndPredict` and `…/predict` allow the three requests, and `…/execute` allows `_execute`. PPL's `kmeans` and `ad` need `…/trainAndPredict`. The search for the rows is made with
the rights of the same user: an index that they may not read cannot be learned from, and
[hidden fields and documents](../users-and-roles/) stay hidden.

## What differs from OpenSearch

- K-means puts the same rows in the same groups each time. OpenSearch begins with random centres, so there group 0 can be group 1 in the
  next answer.
- The forests give the same scores for the same rows each time. Those of `batch_rcf` are close to OpenSearch's, whose trees begin at random. `fit_rcf` uses
  the newer forest of [anomaly detection](../anomaly-detection/), so its scores differ a little more, and only the order of the rows counts, not the time between them.
- A forest that is kept takes at most 2 MB. An unknown `time_zone` is a 400, where OpenSearch takes UTC.
- PPL's `ml` takes the names of arguments that OpenSearch documents, such as `centroids`, and refuses unknown ones. OpenSearch reads
  other names there and ignores what it does not know. `time_decay=0.01` works, where OpenSearch answers a 500.
- `anomaly_localization` needs `aggregations`, a `min_time_interval` above 0 and `num_outputs`: a 400 without them, where OpenSearch answers a 500 or
  never. It counts every group, where OpenSearch estimates those of the first stretch.
- When a sum falls but stays above 0, the groups that fell least come first, as in OpenSearch. Ask for many with `num_outputs`.
- `metrics_correlation` needs a model that only PyTorch runs. It is refused with the text that OpenSearch has when it is turned off, as it is by default.
- `_train_predict` with a regression is refused with a 400 that says so, where OpenSearch fails with a 500.
- Models cannot be moved between OpenSearch and Edgewit: OpenSearch keeps them as objects of Java.
