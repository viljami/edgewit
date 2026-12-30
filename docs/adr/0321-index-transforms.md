# 0321. Index transforms: OpenSearch's `_plugins/_transform`

Status: accepted. Spec §4.

## Context

A sensor that reports every ten seconds makes three million documents a year, and most questions are about its days. A rollup job (ADR 0013) summarizes by time, and its index answers only searches that are written for it. OpenSearch also has [index transforms](https://docs.opensearch.org/3.10/im-plugin/index-transforms/index/): they group documents by any fields and write a plain document for each group, once or as new documents come.

How OpenSearch 3.10.1 answers and what it writes was recorded with about 150 requests, and its plugin was read where an answer does not show the reason.

## Decision

- **The endpoints and answers of the plugin.** `PUT`, `GET`, `HEAD` and `DELETE /_plugins/_transform/{id}`, the list, `_preview`, `_start`, `_stop` and `_explain`, with its validation, its defaults and its words.
- **The logic is a crate without IO,** `edgewit-transform`, as for alerting (ADR 0195): what a definition is, when it is due, the searches of a run, the documents that their answers become, and how far a transform is. The server stores it, searches and writes.
- **A run is made of ordinary requests** to the API of the whole cluster: a composite aggregation for each page of groups, and a `_bulk` with a document for each group. So a transform uses the limits, the breakers and the queues of every other client, and works the same on one node and on many. The searches read the primaries and refuse partial results.
- **It reads and writes as the user who wrote it,** with the roles that the user has at that time, as monitors do. Document- and field-level security apply. Writing or previewing a transform needs `cluster:admin/opendistro/transform/*` and `indices:data/read/search` on the source, and writing also `indices:data/write/index` on the target.
- **The id of a target document is a hash** of the id of the transform and the key of the group, so a group that is computed again replaces its document.
- **A continuous transform follows the `_seq_no` of each shard.** The first run goes over the whole source. Later ones search, in each shard with something new, for the groups of the operations after the last one that was covered, and compute these groups anew from all their documents. The UUID of the index is kept too, so that an index made anew with the same name is read from its start.
- **The newest `_seq_no` is the newest that a search finds.** OpenSearch takes the newest that was written. A document that was written and not refreshed when a run starts would then count as covered without having been read.
- **State and definition are one file,** `<data_dir>/_transform/transforms.json`, replaced at once and published to the cluster like the monitors. A run writes how far it is every five seconds and at its end. After a restart, a run over the whole source goes on from there.
- **The cluster manager runs them,** two at a time, and looks every second for those that are due. A transform is never started while it still runs.
- **A run that fails says why and turns the transform off,** as in the plugin. A cluster that is too busy (429, 503) is asked three times more before that.

## Documented divergences

- The aggregation `scripted_metric` is refused: Edgewit does not have it. (Runs since [ADR 0496](0496-scripts-in-search-pipelines-and-transforms.md).)
- `_doc_count` in a document is a field like any other. OpenSearch counts such a document as many in the aggregations over the target. `transform._doc_count` has the same number: sum it.
- An aggregation without a value is `null` in the target, and `"NaN"` or `"-Infinity"` in OpenSearch.
- `_stop` ends a run that goes on. OpenSearch lets it come to its end.
- An unknown time zone or interval is a 400. OpenSearch answers with a 500, or not at all. Two groups with the same target field are refused, and OpenSearch does not answer.
- The definition shows the query and the aggregations as they were written, without the defaults of an aggregation.
- The permissions on the source and the target are checked when a transform is written, not only when it runs.
- The ids of target documents are not those that OpenSearch would give.
- The ISM action `transform` and the settings `plugins.transform.internal.*` are not there.

As in OpenSearch, a deleted document does not change its group until another document of the group is written.

## Consequences

`_plugins/_transform` cannot be the path of a sidecar plugin (ADR 0051) any more.
