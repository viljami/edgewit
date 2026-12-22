---
title: Following an index
description: The change feed, GET /_edgewit/{index}/_changes, gives another system every document change and delete since a cursor, so it can keep a copy of an index.
---

A cache, a second database, a sync job to the cloud or another device can follow an Edgewit index through its
change feed: read everything once, then only what changed, deletes included. No timestamp field is needed, and late
writes and deletes are never missed.

To copy an index to OpenSearch you need no program of your own: a [forwarding rule](../forwarding/) follows the feed
for you.

```sh
curl -u "admin:$EDGEWIT_PASSWORD" 'localhost:9200/_edgewit/logs/_changes?size=1000'
```

```json
{
  "_index": "logs",
  "changes": [
    {"_shard": 0, "_seq_no": 41, "_id": "a", "_version": 3, "op": "index", "_source": {"level": "warn"}},
    {"_shard": 0, "_seq_no": 42, "_id": "b", "_version": 2, "op": "delete"}
  ],
  "next": "43"
}
```

Store `next` together with what you applied, and send it back as `since` on the next read:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" 'localhost:9200/_edgewit/logs/_changes?since=43'
```

The feed is an Edgewit-only endpoint. OpenSearch has no REST API for it: its cross-cluster replication reads the same
`_seq_no` history over its internal transport. Design notes are in
[ADR 0074](https://github.com/viljami/edgewit/blob/main/docs/adr/0074-change-feed.md).

## What a read answers

- **`index`**: a document whose last write has a `_seq_no` at or after your position, with its `_source` (left out
  with `_source=false`). Apply it as an upsert by `_id`.
- **`delete`**: a document deleted since your position. Remove it by `_id`.

Changes come in `(_seq_no, _shard)` order, at most `size` (default 1000, at most 10,000).

**You get the latest state, not every write.** A document written three times since your position appears once, at
its last write. Applying the changes in order leaves your copy with the index's documents.

**You see what a search sees.** A change appears once a refresh made it searchable (every second by default), and
`next` never skips a write that is not visible yet. Read again later to get it.

## The cursor

`since` holds one entry per shard, separated by commas, in shard order. For a one-shard index it is a single
`_seq_no`, so you can start from any `_seq_no` you know. Leave `since` out to start from the beginning.

When `size` cuts a read short, a shard's entry looks like `120~5000`: the position, and a horizon the server uses to
tell exactly which deletes you still need. Treat `next` as opaque and send it back as it is.

## Starting over: 410

Each shard keeps its last 10,000 deletes. If you fall further behind than that, or more than 10,000 deletes happen on
a shard between two pages of a read, the shard can no longer tell you about every delete, and the read answers
**410 `changes_expired_exception`** instead of silently missing one. Clear your copy and read again from the start
(`since` left out or `0`): a read from the start always works.

A position past a shard's last `_seq_no` is a 400. That happens when the index was deleted and created again under
the same name: start over then too.

## Permissions

The feed is the index action `indices:data/read/changes`. OpenSearch's `read` action group grants it, so a role that
can search an index can follow it. A user whose roles restrict the index with document- or field-level security is
refused with 403 for now.

In a cluster any node answers: it reads each shard from the node holding its primary.

## Limits today

- Expiry by `index.data.retention` takes no `_seq_no` and is not in the feed: apply your own retention.
- Each read scans the shard's stored documents. Read up to 10,000 changes at a time and poll every few seconds, not in a
  loop.

Cheaper polls, long polling and document-level security on the feed are on the [roadmap](../../project/roadmap/).
