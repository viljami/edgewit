---
title: Durability
description: When a write is acknowledged, what survives a crash, and when documents become searchable.
---

Edgewit keeps what OpenSearch keeps with its default `index.translog.durability: request`: every write it said yes to.

## The contract

- **Acknowledged means on disk.** A write (index, create, update or delete of one document) is acknowledged only after
  it is appended to the index's write-ahead log (WAL) and the WAL is fsync'd. Concurrent requests share an fsync.
  For `_bulk`, each item's success is its acknowledgement.
- **Crashes lose nothing acknowledged.** After any restart, including `kill -9` and power loss, every acknowledged
  write is applied once recovery finishes. Unacknowledged writes may or may not be.
- **Recovery** replays the WAL from the last index commit. Until it is done, `GET /_cluster/health` reports `red` and
  document APIs answer `503`.
- **Torn writes are safe.** Every WAL record carries a CRC. A partial record at the tail was never acknowledged, so it
  is logged and dropped.
- **Damage to acknowledged writes is an error.** When a record in the middle of the WAL no longer matches its CRC, the
  node does not start. The error names the index, the file and the place of the damage. Move the file away to start
  without the writes in it, and [restore the index](../../guides/backups/) from a snapshot if you need them. Before
  6.1.0, recovery dropped every write behind the damage and only logged it. Damage to the last append still looks like a
  torn write.
- **Encryption changes none of this.** With [encryption on disk](../../guides/encryption/) an append is encrypted, written and
  fsync'd before it is acknowledged, and damage is told from a torn write in the same way.
- **A full disk loses nothing acknowledged.** Writes and refreshes fail with a `500` until there is space again. The
  documents acknowledged before stay in the WAL, and the first refresh that succeeds makes them searchable. Before
  5.1.0, a full disk could lose documents: [update](../../getting-started/installation/) if yours has ever run out of
  space.
- **Clean shutdown replays nothing.** On `SIGTERM` or `SIGINT`, Edgewit stops accepting connections, lets requests in
  flight finish for up to five seconds, commits every changed index and deletes the WAL segments the commit covers.
- **In a cluster,** a write is acknowledged once the primary and every in-sync replica have it in their logs.
- **With [shards in object storage](../../guides/clustering/#keep-shards-in-object-storage)** (7.13.0), a write is
  acknowledged once the repository holds it too, so it outlives the disks of every node. While the repository cannot be
  reached, writes fail.
- **Index metadata is durable too.** An acknowledged create, delete or mapping change survives a crash, and an
  interrupted one never leaves a half-created index.

## Visibility

Searchability follows OpenSearch:

| You send | The write is searchable |
|---|---|
| nothing | within the index's `refresh_interval` (default `1s`) |
| `?refresh=true` | before the response returns |
| `?refresh=wait_for` | when the next refresh has happened, before the response returns |

`GET /{index}/_doc/{id}` is real-time: it sees an acknowledged write at once, refreshed or not.

## How it is proven

- **One node:** four writers stream documents into the release image while CI kills it with `kill -9` at 20 random
  points. After each restart every acknowledged `_id` must be there with its last acknowledged `_source`.
- **A cluster:** on three nodes under constant writes, CI cuts the cluster manager off, slows a disk, kills nodes during
  bulks and sets clocks an hour wrong. After each fault every copy must hold every acknowledged write.
- **An upgrade:** CI replaces a loaded cluster's nodes [one at a time](../../guides/upgrading-a-cluster/) with the new
  release, with the same check.

A killed process leaves its written data in the kernel's cache, so that test cannot tell a synced write from an
unsynced one. A second test can: it records every write, sync, rename and removal the server asks of the disk. When a
response arrives, nothing the request wrote may still be unsynced, and a WAL segment may be deleted only after the
commit that covers it is on disk. The same test fills the disk, frees it, kills the server and counts the documents.

## Tips

- Send [`_bulk` requests of up to 1000 documents and 4 MiB](../../guides/ingestion/#batch-size): each is one fsync per
  index, where 1000 single writes sent one after another are 1000.
- `?refresh=true` on every request makes many small segments. Use it in tests, not in production loads.
