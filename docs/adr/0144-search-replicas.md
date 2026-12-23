# 0144. Copies that only search

Status: accepted. Spec §4 and §6. Builds on ADRs 0022, 0100 and 0142.

## Context

Replicas share the search load, but each takes every write too, and sits on a node that also indexes. A heavy search
slows the writes, and more search capacity costs more of the write path. OpenSearch 3 has search replicas for this:
`index.number_of_search_replicas` copies of each shard on nodes with the `search` role, which read a remote-backed
index's repository, and `_scale`, which leaves an index only those.

## Decision

- **A search copy reads the repository, not the primary.** It downloads the files of the newest uploaded commit it lacks
  and searches them. It gets no writes, is in no write's quorum and never becomes the primary.
- **The primary tells it.** After each upload the primary's node sends the search nodes a message, and each fetches the
  commit. A search node also looks by itself: every second until it has a first commit, then every 30 seconds, in case a
  message was lost.
- **Deletes are fetched again when the term changes.** A deletes file is named by a segment and an operation number, so
  two primaries may give the same name to different deletes. All other files have random names.
- **Search copies are apart in the cluster state** (`Copies.search`: the nodes, and those started). Nothing that decides
  about primaries and replicas sees them.
- **Only nodes whose one role is `search` hold them,** and those hold nothing else, so a node never has two copies of a
  shard. As in OpenSearch, a node with `search` and another role does not start.
- **A search without a `preference` reads only search copies** of an index that wants some, and fails without one.
  `cluster.routing.search_replica.strict: false` lets it read every copy. A `preference` chooses among all.
- **`_scale` has three steps,** led by the node that was asked: the manager blocks writes and publishes that; each node
  commits and uploads its primaries; the manager removes the primaries and replicas. If a step fails, the block is
  lifted. If the leading node dies between two, the index keeps refusing writes until `_scale` is sent again, in either
  direction.
- **The primaries come back as after a loss (ADR 0142):** a new term that starts from the repositories.
- **A cluster of mixed versions** refuses both until every node knows them.

## Alternatives

- **Segments from the primary, as segment replication sends them:** fresher by the time of an upload, but each search node
  would then load the nodes that write, and none could answer once the primary is gone.
- **Polling the repository alone:** no message to lose, but a listing per shard and second costs money in an object store.

## Consequences

- A write is seen by searches after the refresh, the upload and the download: `?refresh=true` does not wait for search
  copies, as in OpenSearch.
- **Documented divergences:** `index.auto_expand_search_replicas` is unknown. A lost search copy starts on another node at
  once; OpenSearch waits `index.unassigned.node_left.delayed_timeout`. Search copies do not move to a search node that
  joins. `index.blocks.search_only` is set by `_scale` alone. Outside a cluster, `_scale` is a 400, and searches read the
  primary.
