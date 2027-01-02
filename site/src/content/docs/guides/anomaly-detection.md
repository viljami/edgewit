---
title: Anomaly detection
description: Have Edgewit learn what is usual in your measurements and say what is not, with OpenSearch's anomaly detection API and no limits to set by hand.
---

A detector looks at your documents at each interval, computes a number or a few, and says how unusual they are. It learns
from the numbers themselves: that the pump is louder in the morning, that Sundays are quiet. You set no limits. The API is
that of [OpenSearch's anomaly detection](https://docs.opensearch.org/3.10/observing-your-data/ad/index/), since 23.0.0.

## Make a detector

This one watches the average current of a pump, each minute:

```bash
curl -X POST localhost:9200/_plugins/_anomaly_detection/detectors -H 'content-type: application/json' -d '{
  "name": "pump",
  "time_field": "at",
  "indices": ["readings"],
  "feature_attributes": [{
    "feature_name": "amps",
    "feature_enabled": true,
    "aggregation_query": {"amps": {"avg": {"field": "amps"}}}
  }],
  "detection_interval": {"period": {"interval": 1, "unit": "Minutes"}},
  "window_delay": {"period": {"interval": 10, "unit": "Seconds"}}
}'
```

The answer has the `_id` of the detector, which the other requests need. The index has to be there and to have documents
with the field.

| Field | What it says |
|---|---|
| `indices`, `time_field` | What to watch. Wildcards work, and the field is a `date` |
| `feature_attributes` | Up to five features, each an aggregation that gives one number |
| `detection_interval` | How long an interval is, in `Seconds` or `Minutes` |
| `window_delay` | How long to wait for documents that come late |
| `filter_query` | Which documents count. All of them without it |
| `category_field` | One or two `keyword` or `ip` fields: each value gets a model of its own, see below |
| `shingle_size` | How many intervals in a row are looked at together. 8 without it. Take more for slow changes |
| `rules` | Differences to ignore. Without them, a feature may be off by 20% |
| `imputation_option` | What stands for a missing value: `ZERO`, `PREVIOUS` or `FIXED_VALUES` |
| `result_index` | An index of your own for the results, whose name begins with `opensearch-ad-plugin-result-` |

In an interval without documents, an average is missing and a sum or a count is 0. So count documents to notice when they
stop coming. (Until 38.0.0 every such interval was missing.)

`POST …/detectors/_validate` checks the same body without storing it, and `…/_validate/model` also whether there are enough
documents to learn from. `POST …/detectors/_suggest/detection_interval,history,window_delay` looks at the documents and says
what would suit them (38.0.0).

## Try it on what you have

Give `_start` two times, in milliseconds since 1970, and the detector looks at the documents between them once:

```bash
curl -X POST localhost:9200/_plugins/_anomaly_detection/detectors/$ID/_start \
  -H 'content-type: application/json' -d '{"start_time": START_TIME, "end_time": END_TIME}'
curl "localhost:9200/_plugins/_anomaly_detection/detectors/$ID?task=true"
```

The second request says how far it is, in `historical_analysis_task`. Then ask for the anomalies, the worst first:

```bash
curl localhost:9200/_plugins/_anomaly_detection/detectors/results/_search \
  -H 'content-type: application/json' -d '{
  "query": {"range": {"anomaly_grade": {"gt": 0}}},
  "sort": [{"anomaly_grade": "desc"}]
}'
```

```json
{
  "detector_id": "AaKy1mC-Qd_2TBOVTc5D",
  "data_start_time": 1797562800000,
  "data_end_time": 1797563400000,
  "feature_data": [{"feature_id": "AaKy1mC613RGw9Bzy1uU", "feature_name": "amps", "data": 5.75}],
  "anomaly_score": 1.0,
  "anomaly_grade": 0.56,
  "confidence": 0.99,
  "expected_values": [{"likelihood": 1.0, "value_list": [{"feature_id": "AaKy1mC613RGw9Bzy1uU", "data": 2.02}]}]
}
```

- `anomaly_grade` is how much of an anomaly it is, from 0, which is none, to 1.
- `confidence` is how sure the model is of itself. It grows with the documents that the model has seen.
- `expected_values` is what would have been usual, and `relevant_attribution` how much each feature had to do with it.
- `approx_anomaly_start_time` is there when the odd values began before this interval.

`_preview` with `period_start` and `period_end` shows the results for up to 10,000 intervals and stores nothing.

## Watch what comes in

```bash
curl -X POST localhost:9200/_plugins/_anomaly_detection/detectors/$ID/_start
curl localhost:9200/_plugins/_anomaly_detection/detectors/$ID/_profile
```

Without a body, the detector learns from the intervals before now and then looks at each new one. A model needs 32
intervals with documents. Until then `_profile` says `INIT`, and after that `RUNNING`. `_stop` turns it off.

What a model has learned survives a restart, and in a cluster the next manager goes on with it. The detector then catches
up on what it missed: the last 1000 intervals, or 10 with a `category_field`.

To know what comes next instead, make a [forecaster](../forecasting/).

To be told, make a [monitor](../alerting/) over `.opendistro-anomaly-results*` that looks for an `anomaly_grade` above 0.7,
or whatever is worth a message to you.

## A model for each machine

With `"category_field": ["machine"]`, each machine is compared with itself. This finds the entities with the worst anomalies:

```bash
curl localhost:9200/_plugins/_anomaly_detection/detectors/$ID/results/_topAnomalies \
  -H 'content-type: application/json' -d '{"size": 3, "start_time_ms": START_TIME, "end_time_ms": END_TIME}'
```

A look at old documents takes the first 1000 entities. Among those that are watched, a detector has a model for each as long
as there is memory.

## What it costs

A model with one feature takes about 0.4 MB of memory, and an interval about a millisecond of one core. All models together
take at most a tenth of the memory of the node. Entities that find no room are left out, and the `error` of the detector
says how many. There can be 1000 detectors without categories and 10 with some.

## Where the results are

Results are in `.opendistro-anomaly-results-history-…`, behind the alias `.opendistro-anomaly-results`. A new index begins
every 7 days, and is deleted 30 days after that. It has a replica when the cluster has a second data node at that time. `DELETE …/detectors/results` with a `query` deletes some earlier. A
`result_index` of your own takes `result_index_min_age` and `result_index_ttl`, in days.

## Permissions

A detector reads as the user who wrote it last, with the roles that the user has when it looks. That user needs
`indices:data/read/search` on the indices. Making, starting and deleting detectors and reading their results takes the
cluster permissions `cluster:admin/opendistro/ad/*`, such as `cluster:admin/opendistro/ad/result/search`. Everybody with that
one reads the results of all detectors, as in OpenSearch: for numbers that not everybody may see, name a `result_index` and
give rights to that. With security on, a search of detectors or results cannot look up documents of other indices, ask a model or
name a search pipeline (403).

## Compared with OpenSearch

The forest is the same: for the same rows and the same random numbers it gives the same scores as the library that OpenSearch
uses. Since random numbers differ from run to run, two runs of either differ in the last digits.

Missing are insights, `source_type: PPL`, indices of other clusters, `flatten_custom_result_index` and the settings
`plugins.anomaly_detection.*`. The other differences are in the [compatibility table](../../reference/compatibility/).
