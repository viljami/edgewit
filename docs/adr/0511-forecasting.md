# 0511: Forecasting, OpenSearch's `_plugins/_forecast`

- Date: 2027-01-02
- Extends: [ADR 0346](0346-anomaly-detection.md)

## Context

Anomaly detection says what is odd now. OpenSearch's [forecasting](https://docs.opensearch.org/3.10/observing-your-data/forecast/index/), in the same plugin since 3.1, says what comes next, with the same random cut forest: a value for each of the
next intervals, and the range it will most likely lie in. ADR 0346 left it out, and the forest's crate was made so that it could follow.

OpenSearch 3.10.1 was asked 88 definitions, and then 190 requests to start, try, search and profile forecasters. Its code and that of the library, version 4.4.0, were read where an answer does not show the reason.

## Decision

- **Forecasters and detectors are one thing with two purposes** (`Purpose`). They are read, checked, stored, started and run by the same code, and differ in names, limits, states and texts. Forecasters have a file of their own, `<data_dir>/_forecast/forecasters.json`,
  which the cluster shares like that of the detectors.
- **The maths is the library's,** in `edgewit-forest`: the caster, which extends the last rows by what the forest finds likely, scales that back, and widens the range by how wrong earlier forecasts were.
- **Results have the names and the form of OpenSearch:** for each interval one document with the actual value, and one for each interval ahead, in `opensearch-forecast-results-history-<date>-<n>` behind the alias `opensearch-forecast-results`, or in a `result_index`.
  A model that learns from old rows writes the forecasts after each of them, so that they can be compared with what came. They are made and written in pieces of about 5,000 documents, since 10,000 rows with 180 intervals ahead are 1.8 million.
- **An interval without documents has the values of its aggregations,** as in OpenSearch: a sum or a count is 0, an average is missing. Before the first document there is nothing. This goes for detectors too, which had counted every such interval as missing. Looks at
  old documents still skip them, as OpenSearch's do. An entity that comes back gets the intervals that it missed.
- **`_suggest` and `_validate/model` look at the documents** for a good interval, the history and the delay, for both purposes. Detectors also gain `/{nodeId}/stats`.
- **Top forecasts are those of one forecaster.** OpenSearch takes whatever the filter finds in the results, also those of other forecasters. Here `forecaster_id` is always part of the filter.
- `_forecast` is a name that no sidecar can have (ADR 0051), so a node with such a sidecar does not start. That is a breaking change, as it was in 36.0.0.

## Verification

- Eight runs of the Java library, over a daily rhythm, spikes, a new level, missing rows, a growing series and others, are recorded with every forecast and range. `edgewit-forest` gives the same.
- On the same documents, a forecaster with categories gave the same range as OpenSearch to seven digits for one entity. Others differ by 1 to 2%, as two runs of OpenSearch do, which draws other random numbers in each.
- All recorded answers are compared. What differs is below.

## Documented divergences

- A trial ends as soon as its forecasts are written. OpenSearch looks for them after 10 seconds.
- `filter_query` is shown as it was written. `schema_version` is always 0, and an empty `category_field` is not shown.
- Some values of the wrong type, such as a text for `indices` or `forecast_interval`, have another text in their 400. An empty `aggregation_query` is a 400 and not a 500.
- Results have no `user`. A search for tasks before the first one finds nothing and is no 404.
- `source_type: PPL`, indices of other clusters, `flatten_custom_result_index` and the settings `plugins.forecast.*` are not there. The limits are their defaults.

## Consequences

- A model takes about 0.4 MB of memory with a shingle of 8 intervals, 0.9 MB with 24, and 1.8 MB more for a horizon of 384. Its models count in the tenth of the node's memory that those of detectors have.
- A detector of a sum or a count sees that documents stop coming. Until now it called that an error.
