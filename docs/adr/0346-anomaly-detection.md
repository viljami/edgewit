# 0346. Anomaly detection: OpenSearch's `_plugins/_anomaly_detection`

Status: accepted, extended by [ADR 0511](0511-forecasting.md): `_suggest` and a better interval in `_validate/model` are there, and an interval without documents has a sum of 0. Spec §4.

## Context

A limit such as "warn above 80 degrees" needs somebody who knows the limit, and one for each machine and season. OpenSearch's [anomaly detection](https://docs.opensearch.org/3.10/observing-your-data/ad/index/) learns from a stream of numbers what is usual, with a [random cut forest](https://github.com/aws/random-cut-forest-by-aws), and says how odd each new interval is. This fits the edge, where machines measure themselves and nobody watches.

OpenSearch 3.10.1 was asked about 200 questions on the same data, and its plugin (Apache 2.0) and the library behind it (Apache 2.0, version 4.4.0) were read where an answer does not show the reason.

## Decision

- **The forest is a crate of our own,** `edgewit-forest`, with no IO and no dependencies but numbers and serialization. It has what the plugin uses of the library: the forest, the scaling of the input, the threshold and the expected values. It takes the same random numbers in the same order, so the same rows give the same scores. The Rust crate `random_cut_forest` of the same project lacks the newer parts that decide about grades, and needs unsafe code.
- **Detectors are a crate without IO too,** `edgewit-detector`: what a detector is, the searches it makes, the rows that the answers become, the model and the documents of results. The server stores, searches and writes.
- **A look is made of ordinary requests** to the API of the whole cluster, as for transforms (ADR 0321): a `date_histogram` for one series, and a composite aggregation for each interval of a detector with categories. It reads with the roles that its author has at that time.
- **The cluster manager runs all of them,** two at a time, one of them on old documents. A model takes an interval in about a millisecond, so one node is enough for the thousand detectors that OpenSearch allows, and nothing has to be handed around. Models live in memory, at most a tenth of the node's. Entities that find no room are left out, and the detector says how many.
- **What a model knows is kept** in the index `.opendistro-anomaly-checkpoints`: when it is new, every 12 hours, and when the detector stops. After a restart or on the next manager, a model goes on from there and catches up on what came since. Results of the time in between are written then, at most 1000 intervals, or 10 with categories.
- **The id of a result is made of its model, its task and its interval,** so an interval that is looked at twice has one result.
- **Definitions, jobs and tasks are one file,** `<data_dir>/_anomaly_detection/detectors.json`, replaced at once and published to the cluster like the transforms.
- **Results have the names and the form of OpenSearch:** `.opendistro-anomaly-results-history-<date>-<n>` behind the alias `.opendistro-anomaly-results`, or an index that the detector names. A new one begins after 7 days, and old ones go after 30 more.

## Verification

- 21 runs of the Java library, with one to five series, missing rows, new levels and rules, are recorded with every score, threshold, grade and expected value. `edgewit-forest` gives the same.
- On the same documents, a look at the past finds the same anomalies as OpenSearch, with nearly the same scores. They are not equal, since OpenSearch draws other random numbers in each run.
- 136 requests to make or check a detector were compared.

## Documented divergences

- Mistakes in a request that OpenSearch answers with a 500, such as a name that is too long or a time field that is no date, are a 400.
- The `filter_query` is shown as it was written, without the defaults of its queries.
- `_preview` looks at every interval, up to 10,000. OpenSearch looks at a sample and fills in the others.
- A look at old documents of a detector with categories is one task, without a child for each entity. One that a restart ends begins again.
- `_validate/model` says when documents are too few or too late, and does not look for a better interval.
- `_suggest`, `insights`, `source_type: PPL`, indices of other clusters and `flatten_custom_result_index` are not there.
- The settings `plugins.anomaly_detection.*` are not there. The limits are their defaults.

## Consequences

- The image grows by about 0.5 MB, compressed.
- A sidecar plugin (ADR 0051) could be named `_anomaly_detection` and take the place of the built-in one until 36.0.0, which refuses the name.
- Forecasting, which OpenSearch builds on the same forest, can use `edgewit-forest`.
