---
title: Forecasting
description: Have Edgewit say what your measurements will be in the next hours and how sure that is, with OpenSearch's forecasting API.
---

A forecaster learns the rhythm of your numbers and says how they go on: for each of the next intervals a value, and the range that
it will most likely lie in. It uses the same model as [anomaly detection](../anomaly-detection/), and the API is that of
[OpenSearch's forecasting](https://docs.opensearch.org/3.10/observing-your-data/forecast/index/), since 38.0.0.

## Make a forecaster

This one adds up the electricity of each meter, hour by hour, and looks a day ahead:

```bash
curl -X POST localhost:9200/_plugins/_forecast/forecasters -H 'content-type: application/json' -d '{
  "name": "meters",
  "time_field": "at",
  "indices": ["meters"],
  "category_field": ["meter"],
  "feature_attributes": [{
    "feature_name": "kwh",
    "feature_enabled": true,
    "aggregation_query": {"kwh": {"sum": {"field": "kwh"}}}
  }],
  "forecast_interval": {"period": {"interval": 60, "unit": "Minutes"}},
  "horizon": 24,
  "shingle_size": 24,
  "history": 600
}'
```

The answer has the `_id` of the forecaster, which the other requests need.

| Field | What it says |
|---|---|
| `indices`, `time_field` | What to look at. Wildcards work, and the field is a `date` |
| `feature_attributes` | One feature: an aggregation that gives one number |
| `forecast_interval` | How long an interval is, in `Seconds` or `Minutes` |
| `horizon` | How many intervals to look ahead, up to 384 |
| `shingle_size` | How many intervals in a row are looked at together. Take one full round of what repeats, such as 24 hours of a day |
| `history` | How many intervals before now to learn from |
| `window_delay` | How long to wait for documents that come late |
| `filter_query` | Which documents count. All of them without it |
| `category_field` | One or two `keyword` or `ip` fields: each value gets a model and forecasts of its own |
| `imputation_option` | What stands for a missing value: `ZERO`, `PREVIOUS` or `FIXED_VALUES` |
| `result_index` | An index of your own for the results, whose name begins with `opensearch-forecast-result-` |

If you don't know what to write, ask. The body is the forecaster as far as you have it, and the answer suits your documents:

```bash
curl -X POST localhost:9200/_plugins/_forecast/forecasters/_suggest/forecast_interval,horizon,history,window_delay \
  -H 'content-type: application/json' -d @forecaster.json
```

`POST …/forecasters/_validate/model` says whether the documents are enough to learn from.

## Try it once

```bash
curl -X POST localhost:9200/_plugins/_forecast/forecasters/$ID/_run_once
curl "localhost:9200/_plugins/_forecast/forecasters/$ID?task=true"
```

The forecaster learns from its `history` and says after each interval what it expected at that time. So you can compare its
forecasts with what came, before you trust one. When `run_once_task` has the state `TEST_COMPLETE`, the results are there. With
`INIT_TEST_FAILED`, `error` says why not.

## Read the forecasts

Results are documents in `opensearch-forecast-results*`. This asks for the newest forecasts of one meter:

```bash
curl localhost:9200/opensearch-forecast-results/_search -H 'content-type: application/json' -d '{
  "size": 24,
  "query": {"bool": {"filter": [
    {"term": {"task_id": "TASK_ID"}},
    {"exists": {"field": "horizon_index"}},
    {"nested": {"path": "entity", "query": {"term": {"entity.value": "bakery"}}}}
  ]}},
  "sort": [{"data_end_time": "desc"}, {"horizon_index": "asc"}]
}'
```

The bakery turns its ovens on at night. This is its twentieth hour ahead:

```json
{
  "forecaster_id": "forecast-AaLVetHDlmlG-ETdwH2o",
  "entity": [{"name": "meter", "value": "bakery"}],
  "data_end_time": 1798877925830,
  "horizon_index": 20,
  "forecast_data_start_time": 1798946325830,
  "forecast_data_end_time": 1798949925830,
  "forecast_value": 32.060867,
  "forecast_lower_bound": 30.111736,
  "forecast_upper_bound": 36.754105,
  "confidence_interval_width": 6.6423683
}
```

- `forecast_value` is what is most likely, and the two bounds are the range around it.
- `horizon_index` is how many intervals ahead that is, and `forecast_data_start_time` when it begins.
- `data_end_time` is the end of the last interval that the forecaster knew.
- Each interval also has a document without a `horizon_index`, with the actual value in `feature_data`.

Forecasts of a forecaster that goes on have no `task_id`. Ask for its `forecaster_id` then.

## Which will be highest

`_topForecasts` compares the values of a `category_field`. `forecast_from` is the `data_end_time` of the forecasts that count:

```bash
curl localhost:9200/_plugins/_forecast/forecasters/$ID/results/_topForecasts -H 'content-type: application/json' -d '{
  "split_by": "meter",
  "forecast_from": DATA_END_TIME,
  "run_once": true,
  "task_id": "TASK_ID",
  "filter_by": "BUILD_IN_QUERY",
  "build_in_query": "MAX_VALUE_WITHIN_THE_HORIZON"
}'
```

```json
{"buckets": [
  {"bucket_index": 0, "key": {"meter": "bakery"}, "doc_count": 24, "MAX_VALUE_WITHIN_THE_HORIZON": 32.060867},
  {"bucket_index": 1, "key": {"meter": "sauna"}, "doc_count": 24, "MAX_VALUE_WITHIN_THE_HORIZON": 29.766773},
  {"bucket_index": 2, "key": {"meter": "office"}, "doc_count": 24, "MAX_VALUE_WITHIN_THE_HORIZON": 14.904812}
]}
```

| `build_in_query` | First comes |
|---|---|
| `MAX_VALUE_WITHIN_THE_HORIZON`, `MIN_VALUE_WITHIN_THE_HORIZON` | the highest or the lowest forecast |
| `MIN_CONFIDENCE_INTERVAL_WIDTH`, `MAX_CONFIDENCE_INTERVAL_WIDTH` | the surest or the least sure forecast |
| `DISTANCE_TO_THRESHOLD_VALUE` | the one furthest beyond `threshold`, which `relation_to_threshold` puts above (`GREATER_THAN`) or below (`LESS_THAN`) |

With `"filter_by": "CUSTOM_QUERY"`, a `filter_query` and `subaggregations` of your own decide.

## Have it go on

```bash
curl -X POST localhost:9200/_plugins/_forecast/forecasters/$ID/_start
curl localhost:9200/_plugins/_forecast/forecasters/$ID/_profile
```

After each interval, the forecaster writes what comes next. `_stop` turns it off, and it has to be off before it can be changed,
deleted or tried. What a model has learned survives a restart, and in a cluster the next manager goes on with it.

To be told before something happens, make a [monitor](../alerting/) over `opensearch-forecast-results*` that looks for a
`forecast_value` above your limit.

## What it costs

A model takes about 0.4 MB of memory with a `shingle_size` of 8, and 0.9 MB with 24. Looking 384 intervals ahead takes 1.8 MB more.
Together with the models of anomaly detection, all of them take at
most a tenth of the memory of the node. Each interval writes `horizon` and one documents for each entity: a hundred meters with 24
hours ahead are 2,500 documents an hour. A trial writes as many for each interval of the history.

## Where the results are

Results are in `opensearch-forecast-results-history-…`, behind the alias `opensearch-forecast-results`. A new index begins every 7
days, and is deleted 30 days after that. A `result_index` of your own takes `result_index_min_age` and
`result_index_ttl`, in days.

## Permissions

A forecaster reads as the user who wrote it last, with the roles that the user has when it looks. That user needs
`indices:data/read/search` on the indices. Making, starting and deleting forecasters takes the cluster permissions
`cluster:admin/plugin/forecast/*`. Results are read like any index, so give rights to `opensearch-forecast-results*` only to those who
may see all forecasts, and name a `result_index` for numbers that not everybody may see.

## Compared with OpenSearch

The maths is the same: for the same rows and the same random numbers it gives the same forecasts as the library that OpenSearch uses.

Missing are `source_type: PPL`, indices of other clusters, `flatten_custom_result_index` and the settings `plugins.forecast.*`. The other
differences are in the [compatibility table](../../reference/compatibility/).
