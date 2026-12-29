---
title: Upgrading to 33.0
description: In Edgewit 33.0, updates go through ingest pipelines, a statement of SQL or PPL ends after five minutes, and a cluster makes no new index while every disk is nearly full.
---

Edgewit 33.0 runs ingest pipelines on updates, and has two limits of OpenSearch that act by themselves. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

## Indices with an ingest pipeline

This concerns indices with `index.default_pipeline` or `index.final_pipeline`. Before 33.0 only new documents went through them. Now [updates do too](../../guides/ingestion/#pipelines-and-updates), as in OpenSearch. Look at pipelines that

- **add something each time,** such as `append` to a list or a `date_index_name`: they run again with each update;
- **drop a document:** its update writes nothing;
- **change `_index` or `_id`,** or split the document: `_update` and `_update_by_query` answer a 400.

To write matches again without the default pipeline, use `_update_by_query?pipeline=_none`.

## Statements that take minutes

A statement of SQL or PPL that takes longer than five minutes ends with a 504, `Query execution timed out after 5m`. If you have such statements, give them more time:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' \
  -d '{"persistent": {"plugins.ppl.query.timeout": "1h"}}'
```

The setting is new in 33.0, so set it after the upgrade. It holds for SQL too.

## Clusters with full disks

This concerns clusters with two data nodes or more.

| If | Before | Since 33.0 |
|---|---|---|
| every data node is past the high disk watermark (90%) | `PUT /{index}` made an index whose shards stayed unassigned | a 403 `index_create_block_exception`, until one node has room |
| you set `cluster.blocks.create_index: true` yourself | it stayed | it is released within 30 seconds, unless every disk is nearly full |

To keep a block of your own, set `cluster.blocks.create_index.auto_release` to `false` as well.
