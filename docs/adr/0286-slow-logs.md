# 0286. Slow logs

Status: accepted. Spec §4 (index settings).

## Context

OpenSearch logs each search and each write that takes longer than its index allows (`index.search.slowlog.*`, `index.indexing.slowlog.*`). It is how the one slow query of a dashboard is found, and definitions copied from OpenSearch have these settings. Edgewit refused them as unknown, and had no log of single searches at all.

## Decision

- **The 16 settings work**: thresholds for `warn`, `info`, `debug` and `trace` of the query phase, the fetch phase and writes, the `level` of each log, and `source` and `reformat` of the indexing one. They change on an open index, and nothing is logged by default.
- **Lines go to the server's log on stderr**, as everything else Edgewit logs (ADR 0003), under the names of OpenSearch's loggers: `index.search.slowlog.query`, `index.search.slowlog.fetch` and `index.indexing.slowlog.index`. They are written whatever `log.level` is: the thresholds are the choice of the index.
- **The words are those of OpenSearch's plain log**: `[logs][0] took[1.2s], took_millis[1234], total_hits[7 hits], stats[], search_type[QUERY_THEN_FETCH], total_shards[1], source[…], id[…]`, so a parser written for it works.
- **Times are per shard**, as there. The query phase is the time that `_stats` counts. The hits of all shards of a node are read together, so each shard has the part of that time that its hits are of all hits. A write has the time to plan and to index it, without the sync of the log, which it shares with the others of its request.
- **`X-Opaque-Id` reaches the log** also from other threads and other nodes, in the header of the requests between nodes.
- **An index without thresholds pays nothing** but a look at its settings: the body of a search is copied only when one of its indices has a slow log.
- **Control characters are escaped.** In OpenSearch an id with a line break starts a line of its own, with which a client could forge the log.

## Consequences

- **Documented divergences.** `source` is the body as it was sent, without spaces, where OpenSearch writes it with all defaults. `total_hits` in the fetch log is that of the query, where OpenSearch writes `-1`. `request_id` is left out. In a cluster, `total_shards` counts the shards that the node searched, and a write is logged by its primary only. `_count` is not logged. The JSON files, `cluster.search.request.slowlog.*` and `index.tiered.storage.slowlog.*` do not exist.
- The slow logs show queries and documents to whoever reads the server's log, as in OpenSearch. `source: false` leaves documents out.
