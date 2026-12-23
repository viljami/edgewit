# 0142. Remote-backed storage

Status: accepted. Spec §4, §6 and §7. Builds on ADRs 0025, 0069, 0100 and 0051.

## Context

Without replicas, a shard is on one disk. When the node is gone, its documents are gone, but for the last snapshot.
OpenSearch keeps such indices in a repository too: segments after each refresh, and the log of every write before it is
acknowledged. A lost primary then starts on another node with everything that was acknowledged.

## Decision

- **The configuration is OpenSearch's.** `node.attr.remote_store.*` names the repositories for segments and the log, and
  what they are. Every new index is then remote-backed and copies segments. The node keeps the repositories as system
  repositories, which requests cannot change or delete. Credentials come from the environment, as for snapshots.
- **All nodes of a cluster keep their indices in the same place**, as any of them may hold any shard. A node with other
  attributes is refused at the join, with OpenSearch's reason.
- **Keys** start with the index's uuid and the shard's number:

  | Key | Holds |
  |---|---|
  | `segments/data/<term>-<file>/<part>` | a segment file, in parts of 8 MiB, so no node holds a whole file in memory |
  | `segments/commits/<term>-<seq_no>` | a manifest: the files of a commit and its `meta.json` |
  | `translog/<term>/<first>-<last>` | the records of the writes that waited together |
  | `translog/<term>/begun` | the term began |

- **A manifest is written last.** A reader takes the newest one, so it never sees half an upload. A file stays for
  10 minutes after the newest manifest stopped naming it, as a primary that takes over may be about to name it.
- **A write is acknowledged once its record is in the repository.** Writes that arrive during an upload share the next
  one. A write whose upload fails answers with an error, though the node may have kept it, as after a timeout.
- **A term ends when a later one begins.** The new primary first writes `begun` under its term, then reads. The old one
  looks for later terms after it wrote a record and before it acknowledges it. So either the new primary reads the
  record, or the old one sees the later term and refuses the write. The repository needs to list what was written before,
  which S3, Azure, Google Cloud and a directory do; it needs no conditional writes.
- **The first upload of a term is a commit of the whole shard**, so a reader needs the records of the newest commit's term
  alone.
- **A lost primary waits for `_remotestore/_restore`**, as in OpenSearch: the node may come back with the files. The restore is
  a command of the cluster state, which picks a live node and raises the primary term. `restored` in the shard's copies
  names the term that starts from the repositories, and the file `restored` in the shard's directory the one that did,
  so a restart does not download again.
- **A download is built beside the shard** and replaces its files at the end. It starts over when a newer commit appeared
  meanwhile.
- **A deleted index leaves the repositories once its deletion is committed.** The node that deleted it removes the index,
  each node its own primaries, in the background. A removal that fails is tried again every second for 10 minutes.
- **A cluster of mixed versions** creates no remote-backed index and restores none until every node knows the command.

## Alternatives

- **Conditional writes** to end a term with one object: not every S3-compatible store has them.
- **Replicas that download from the repository**, as OpenSearch's do: it spares the primary's network and costs a
  download per replica. They copy from the primary, as in ADR 0100.
- **Uploading the log on a timer** (`index.remote_store.translog.buffer_interval`, 650 ms in OpenSearch): each write would
  wait for the timer. Edgewit uploads at once and groups what waits.

## Consequences

- A write waits for at least one upload and one listing. On an object store that is the larger part of its latency; larger
  `_bulk` requests and concurrent writers share it.
- **Documented divergences:** `index.remote_store.translog.buffer_interval` and `remote_store.compatibility_mode` are
  unknown settings. The cluster state is not kept in a repository (`cluster.remote_store.state.enabled`). Replicas do not appear in `_remotestore/stats`, as they download nothing from
  the repository. A closed index without a repository stays closed after `restore_all_shards`, where OpenSearch leaves it
  red. The files are Edgewit's own.
- A restored primary counts as started as soon as it has a node, so `_cluster/health` is green while it downloads, where
  OpenSearch shows it as initializing. Requests to it wait for the download.
- `state.repository` must be set, and nothing is written there, as in OpenSearch without `cluster.remote_store.state.enabled`.
- A node that ends within the seconds between the deletion of an index and its removal leaves the index's objects in the
  repository, under a uuid no index has.
