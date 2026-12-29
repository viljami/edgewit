# 0404: Requests that look after a cluster

- Date: 2026-12-27
- Changes: [ADR 0095](0095-point-in-time-in-a-cluster.md), [ADR 0397](0397-what-each-node-tells.md)

## Context

Eight requests of OpenSearch 3.10.1 that operators and their tools send had no handler in Edgewit. Each needs only what the nodes know already.

## Decision

- **`GET /_upgrade`** shows the size of the indices and how much of it an older version wrote: always 0. A version of Edgewit reads the
  segments of the ones before it as they are.
- **`POST /_upgrade`** writes what is only in the log to segments, as OpenSearch does at the end of an upgrade, and names the version that each
  index is at. A script that calls it after an update goes on working.
- **`GET /_cat/pit_segments`** lists the segments that points in time hold. Deleted and merged segments stay on the disk until
  the last point in time that reads them is freed; this table shows which. Every node reports its own contexts, and the node that got
  the request joins them with the points in time that they belong to.
- **`GET /_cluster/settings/_describe`** tells whether a setting can change while the cluster runs, its default, its type and its limits. It reads the
  table that `PUT /_cluster/settings` checks values with, so the two cannot disagree.
- **`POST /_blockcache/prune`** names the `warm` nodes with `cleared: false`. Only a plugin of OpenSearch brings such a cache. The cache of
  Edgewit's `warm` nodes is emptied with `_filecache/prune`.

## Differences that stay

- `oldest_lucene_segment_version` is the version of the library that wrote the segments, tantivy, as in `_segments`.
- `_upgrade` counts each copy once. OpenSearch counts each primary twice among the successful ones.
- `_describe` shows the settings that Edgewit has. For `cluster.info.update.interval` it leaves out the minimum of 10 seconds, which Edgewit does not enforce.
  Two whole numbers of `ip2geo` are of the type `integer` instead of `long`, and its time limit is shown without the minimum of 1 second.
- `POST /_cluster/deployment`, `_remotestore/metadata` (now ADR 0470), `_tier` and the settings of a replicated index are not part of this.

## Consequences

- A node of an older version does not answer for its points in time. During a rolling update its part is missing.
