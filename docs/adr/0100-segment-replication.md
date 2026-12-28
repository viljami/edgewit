# 0100. Segment replication

Status: accepted. Spec §3 (index settings), §4 (cluster mode). Milestone C16 of the clustering plan.

## Context

A replica in Edgewit indexes every write again, as OpenSearch's default document replication does: each copy spends
the same CPU on analysis, indexing and merging. OpenSearch also offers segment replication
(`index.replication.type: SEGMENT`, fixed at creation): only the primary indexes, and its replicas copy the segment
files it wrote at each refresh. On an edge cluster of small boards, indexing twice is the largest cost of a replica.

## Decision

- **The setting.** `index.replication.type` is `DOCUMENT` (the default) or `SEGMENT`, read at creation in the prefixed,
  nested or plain form, shown by `GET /{index}/_settings` as OpenSearch shows it. Any other value, lower case included,
  is OpenSearch's 400 `illegal_argument_exception` (`Could not parse ReplicationStrategy for [x]`); changing it later is
  OpenSearch's "Can't update non dynamic settings" 400.
- **Writes still reach every copy.** The primary sends each write's WAL records to its replicas before acknowledging,
  as with document replication. A replica of a `SEGMENT` index appends them to its WAL and keeps them in its live map
  for real-time gets, but does not index them. So every acknowledged write is on every in-sync copy's disk, and
  failover loses nothing.
- **Replicas copy segments.** After each commit (refresh) of such a primary it tells its replicas at once, without
  waiting. Each replica asks for the primary's commit (its `meta.json`, segment files and sizes), copies the files it
  lacks in parts of 8 MiB over the transport, then installs the commit: writes `meta.json`, reloads its searcher,
  removes the files no commit names, and rewrites its WAL with only the writes the commit does not hold. A forced
  refresh (`?refresh=true`, `_refresh`) waits for the replicas, so the next search on any copy sees the write. A
  replica that misses a notice copies at the next commit; one copy at a time per shard. Segment files never change
  once written, so only new segments are sent.
- **Taking over.** When a replica becomes the primary it indexes the writes it held, so its next refresh shows every
  acknowledged write. A replica that restarts replays its WAL, as any shard does.
- **Peer recovery** of a new or stale replica still copies documents (ADR 0022, ADR 0052); from then on it copies
  segments.

- **`_cat/segment_replication`.** A replica counts the commits its primary told it of until it holds them, the bytes it
  still has to copy, and how long its last copy took. The coordinating node asks each data node for the lags of its
  replicas. They are kept in memory. `rejected_requests` is always 0, as Edgewit refuses no write because of a
  replica's lag, and `detailed` (the time of each stage) is refused with a 400.

## Consequences

- An index created with `"replication": {"type": "SEGMENT"}` has replicas that use no CPU to index: their cost is the
  network and disk of the new segments, and merged segments are copied again.
- **Documented divergences.** A replica's searches lag its primary by the time to copy the new segments; there is no
  `cluster.indices.replication.strategy` default for new indices; peer recovery copies documents, not files; and a
  rolling upgrade across a tantivy format change must keep primaries and replicas on the same format while it runs.

## Amendment, 8.2.0: files of deletes are of one primary

Tantivy names a file of deletes by its segment and the number of the last operation, so two copies that write to one
segment can give the same name to different deletes. The name and size then say nothing. A replica takes these files
again from another primary, and after a repair, when it wrote files of its own. An upload to a repository (ADR 0142) does
so once per primary term. All other files have random names, and a file replaced while a search reads it is read as the
new one from the next search on.

## Amendment: a copy that breaks off leaves the last commit whole

A replica that takes files of deletes again needs those it has until it installs the new commit: its own last commit
names them, and it may become the primary at any moment. So the new ones are written beside them, as `<name>.new`, and
renamed into place just before `meta.json` is written. When the primary dies during the copy, the replica keeps its last
commit and indexes the writes in its WAL as usual. What a copy left unfinished is removed with the next commit.

## Amendment: a copy commits before it starts to follow

A copy can index writes itself before it learns that it follows its primary, such as one that is opened while the node
takes in a new cluster state. A copy that follows never commits, and one with uncommitted writes of its own takes no
segments. So it would refuse every commit of its primary, and its searches would stay at the last one it had. It now
commits those writes when it starts to follow, and takes the primary's files of deletes again, as after a repair.
