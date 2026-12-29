---
title: Backups
description: Take incremental snapshots of a node or a cluster to a folder, Amazon S3, Azure or Google Cloud, on a schedule, and restore them.
---

A snapshot is a copy of your indices in a **repository**: a directory, or a bucket in Amazon S3 (or a store that speaks
its API, such as MinIO), Azure Blob Storage or Google Cloud Storage. Each snapshot writes only what the repository does
not hold yet. The API is OpenSearch's; the files are Edgewit's own, so OpenSearch cannot read them, nor Edgewit
OpenSearch's.

These examples use `$EDGEWIT_PASSWORD` from the [quick start](../../getting-started/quick-start/).

## Register a repository

### A directory

List the directories repositories may use in `path.repo`, for example in a compose file:

```yaml
    environment:
      - path.repo=/backups
    volumes:
      - backups:/backups
```

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_snapshot/nightly \
  -H 'content-type: application/json' -d '{"type": "fs", "settings": {"location": "nightly"}}'
```

The `location` must lie inside a `path.repo` directory after following symbolic links. In a cluster every node must see
the same directory at the same path, such as an NFS mount, with `path.repo` set on each.

### A bucket

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_snapshot/offsite \
  -H 'content-type: application/json' \
  -d '{"type": "s3", "settings": {"bucket": "edgewit-backups", "region": "eu-north-1"}}'
```

The types are `s3`, `azure` and `gcs`. Their credentials come from
[environment variables](../configuration/#variable-names) on every node and are refused in the repository's settings, so
no secret enters the cluster state.

`POST /_snapshot/offsite/_verify` checks that every node can use the repository.

A cluster that [keeps its shards in object storage](../clustering/#keep-shards-in-object-storage) lists those
repositories too (7.13.0). They hold the latest state of each index, not its past: a deleted document or index is gone
there as well, so take snapshots too.

### How fast, and in what sizes

These are settings of every type of repository (32.0.0). To change one, register the repository again with all its settings.

| Setting | Default | What it does |
|---|---|---|
| `max_snapshot_bytes_per_sec` | `40mb` | What each node writes in a second; `0` for no limit |
| `max_restore_bytes_per_sec` | `0` | What a restore reads in a second |
| `chunk_size` | 8 MB | The most a file of documents holds, unless one document is larger |
| `readonly` | `false` | [Nothing is written into the repository](#share-a-repository-between-clusters) |

A limit slows down only the snapshot. Writes to the indices go on.

To limit how many snapshots run at once, in all repositories, set the cluster setting `snapshot.max_concurrent_operations` (33.0.0). At the limit, another
snapshot, a clone and a deletion are a 409.

### Share a repository between clusters

One cluster takes the snapshots, and another restores them, for example to try a new version with real data. Register the
repository as read-only in the second one (32.0.0):

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_snapshot/production \
  -H 'content-type: application/json' \
  -d '{"type": "s3", "settings": {"bucket": "edgewit-backups", "region": "eu-north-1", "readonly": true}}'
```

It lists, searches and restores the snapshots there. To take, clone or delete one is an error, for a policy too:
`[production] cannot delete snapshot from a readonly repository`.

To encrypt what goes into a repository, see [Encrypt snapshots](../encryption/#encrypt-snapshots) (8.2.0).

## Take and restore a snapshot

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT 'localhost:9200/_snapshot/nightly/2026-12-17?wait_for_completion=true'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST \
  'localhost:9200/_snapshot/nightly/2026-12-17/_restore?wait_for_completion=true' \
  -H 'content-type: application/json' \
  -d '{"indices": "logs-*", "rename_pattern": "(.+)", "rename_replacement": "restored-$1"}'
```

- **In the background:** without `wait_for_completion=true` a snapshot runs on its own. Follow it with
  `GET /_snapshot/nightly/2026-12-17/_status`.
- **The global state** (cluster settings, templates, ingest pipelines and synonyms sets) is part of a snapshot. It is restored only with
  `include_global_state: true`. ISM policies, rollup jobs and transforms are not in it.
- **An existing index is never replaced.** Delete it first, or restore under another name as above.
- **A damaged file fails the restore.** Every file of documents is named by its SHA-256 and checked against it when it is
  read (since 5.2.1). The error names the file, and the restore deletes the indices it began (10.0.0), so you can try another
  snapshot at once.
- **A power cut during a snapshot** ends it: it is listed as `PARTIAL`, or `SUCCESS` if all of it was written (10.0.0). A
  schedule goes on with the next one.
- **A `PARTIAL` snapshot** lacks some shards. A restore refuses an index that lacks one; add `"partial": true` to restore the
  shards that are there (10.0.0).
- **Restored documents** start again at `_version` 1.
- **Deleting a snapshot** removes only the data no other snapshot needs.
- **Memory:** a snapshot and a restore hold a few chunks of at most 8 MB in memory, however large the shard is (33.1.0).
- **In a cluster** each data node writes its own primaries, so the slowest node sets the pace.

## Search a snapshot without restoring it

An old index can stay in the repository and still answer searches (7.13.0). The nodes with the `warm` role read the parts
of its files a search needs, and keep those on their disk in a cache of the size you set.

Give one node or more the role:

```yaml
    environment:
      node.roles: warm
      node.search.cache.size: 50gb
```

A node with other roles too needs `node.search.cache.size`; on one with `warm` alone it is 80% of the disk by default. A
single node can do both: `node.roles: cluster_manager,data,ingest,warm`.

Then delete the index and restore it as `remote_snapshot`:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST \
  'localhost:9200/_snapshot/offsite/2025/_restore?wait_for_completion=true' \
  -H 'content-type: application/json' \
  -d '{"indices": "logs-2025", "storage_type": "remote_snapshot"}'
```

Search it like any other index. Its documents cannot change: a write is a `403`.

- **The first restore of a snapshot** takes as long as an ordinary one: the node you ask makes search files of the
  documents and puts them beside the snapshot. The next one uses them.
- **The first search** of an index downloads what it needs, in parts of 8 MB. Later ones read the cache.
  `GET /_nodes/stats?filter_path=**.aggregate_file_cache` shows how full it is and how often it had the part, and
  `POST /_filecache/prune` empties it (25.5.0).
- **When a warm node is lost**, another one answers for its shards at once: there is nothing to copy. Replicas spread
  searches over more warm nodes.
- **The snapshot stays** as long as an index is searched from it: deleting it is a `409`. Delete the index first.

## On a schedule

A snapshot management policy takes snapshots at set times and deletes old ones. This one runs every night at three,
keeps 30 days, and never fewer than seven:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_plugins/_sm/policies/nightly \
  -H 'content-type: application/json' -d '{
  "creation": {"schedule": {"cron": {"expression": "0 3 * * *", "timezone": "UTC"}}},
  "deletion": {"condition": {"max_age": "30d", "min_count": 7}},
  "snapshot_config": {"repository": "offsite"}
}'
```

`GET /_plugins/_sm/policies/nightly/_explain` shows its last and next runs. ISM policies have a `snapshot` action too,
for example to save an index before deleting it.
