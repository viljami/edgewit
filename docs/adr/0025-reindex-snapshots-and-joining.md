# 0025. Reindex and update by query, `fs` snapshots, and a single node joining a cluster

Status: accepted. Spec §5 (update by query and reindex, snapshots, cluster mode), §6 (`path.repo`). Builds on ADRs
0022 to 0024.

## Context

Four gaps stood between Edgewit and the upgrades and backups people do with OpenSearch: rustls 0.23.49 deprecates the
config builders Edgewit used (and `ring::default_provider` since 0.23.48), so the build broke under `-D warnings`;
there was no `_reindex` or `_update_by_query`, the APIs a mapping change or a new index layout needs; there were no
snapshots, so a cluster had no backup; and a node whose `data_dir` held a single node's indices refused to join a
cluster, so the only way from one node to a cluster was writing the data again.

## Decision

- **One crypto provider.** A small crate, `edgewit-crypto`, builds rustls's ring provider from its non-deprecated
  parts (ring's cipher suites and key exchange groups, webpki's ring signature algorithms, ring's random and key
  loading), and every rustls builder takes it through `builder_with_provider`. aws-lc stays out (ADR 0021).
- **Update by query** is delete by query with another change per match: the document is written again with its
  current source, so it is indexed with today's mappings. **Reindex** reads the matches of `source` and writes them
  into `dest` through `_bulk`, with their ids, in batches of `source.size`. Neither runs scripts. A missing
  destination is created with its template and the first source index's mappings, because Edgewit maps no field
  dynamically. In a cluster both run on every data node over its own primaries (as delete by query does) and the
  counts are summed; reindex writes through the cluster's `_bulk` (`Peers::bulk`), and its coordinating node creates
  the destination through the manager first, so the nodes never race to create it.
- **Snapshots are plain files.** An `fs` repository is a directory under `path.repo`; a snapshot is
  `<snapshot>/snapshot.json` (each index's create body and shard count, times, shard totals) and one JSON-lines file
  per shard holding its WAL records, written while no write reaches the shard. Restoring creates each index from its
  body (renamed, with `index_settings` over it, aliases only with `include_aliases`) and writes the documents back
  through `_bulk`, so restore is the same code on one node and in a cluster. In a cluster each data node writes its
  own primaries into the shared directory, then the coordinating node writes `snapshot.json`, counting a shard file
  that is missing as failed (`PARTIAL`). The registry `repositories.json` is metadata: the manager changes it and
  publishes it with the catalog.
- **A single node joins by restoring itself.** At startup, a node with indices and no cluster state writes them as a
  snapshot into `<data_dir>/import`, deletes them and joins empty, as every node must; once it holds the cluster state
  it restores each index into the cluster, one at a time, keeping `import/plan.json` up to date so a restart finishes
  the move (writing a document twice is harmless: same id, same source). Indices whose names the cluster already had
  when the move began are left in `import` and reported.

## Consequences

- The restored copy of a document starts again at `_version` 1 and `_seq_no` 0; OpenSearch restores segments and
  keeps them. Snapshots are full copies, never incremental; the global state (templates, cluster settings, ISM and
  rollup state) is not in them, and a joining node does not move it either.
- A snapshot holds the documents as JSON, about the size of the sources; restoring re-indexes them, which is slower
  than copying segments but needs no format compatibility between versions.
- `_snapshot/{repo}/_status`, `_clone`, `_verify`, `_cleanup`, other repository types, and `wait_for_completion=false`
  running in the background are not implemented: a snapshot or restore is done when its answer comes.
