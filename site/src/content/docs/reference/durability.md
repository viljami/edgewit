---
title: Durability
description: When a write is acknowledged, what survives a crash, and when documents become searchable.
---

Durability is Edgewit's core promise. It matches OpenSearch's default `index.translog.durability: request`.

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
- **Clean shutdown replays nothing.** On `SIGTERM` or `SIGINT`, Edgewit stops accepting connections, lets requests in
  flight finish for up to five seconds, commits every changed index and deletes the WAL segments the commit covers.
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

CI runs a crash test against the release image: it streams writes, `kill -9`s the container at random points over
many iterations, restarts it, and checks that every acknowledged `_id` is present with its last acknowledged
`_source`.

## Tips

- Batch writes into `_bulk` requests of a few thousand documents: they share fsyncs, which matters on SD cards.
- `?refresh=true` on every request makes many small segments. Use it in tests, not in production loads.
