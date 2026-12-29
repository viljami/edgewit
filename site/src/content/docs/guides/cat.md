---
title: Tables in the terminal
description: The _cat APIs list indices, shards, nodes and more as text. Choose the columns with h, sort with s, and list what there is with help.
---

The `_cat` APIs answer with a table you can read, or pipe to `awk`:

```sh
curl 'localhost:9200/_cat/indices?v&h=index,dc,ss&s=ss:desc'
```

```
index                dc      ss
sensors-2026.12.22 8000 565.4kb
sensors-2026.12.23 5200 362.2kb
devices             120  11.6kb
```

Every one of them takes:

| Parameter | |
|---|---|
| `v` | a line with the column names first |
| `h=index,dc,creation*` | these columns: by name, short name or `*` pattern |
| `s=ss:desc,index` | sort by the first, then by the next. Sizes, counts and times sort by value: `9.6kb` comes before `11.6kb` |
| `help` | the columns, their short names and what they mean, in place of the table |
| `limit=10` | the first ten rows after sorting (27.0.0) |
| `format=json` | the rows as JSON, for a program |
| `format=yaml` | the rows as [YAML](#answers-in-yaml) (27.0.0) |

`bytes=mb` and `time=s` show sizes and times in one unit, on the APIs that have any. `_cat/indices?health=red` lists the red indices
alone, and `_cat/health?ts=false` leaves out the time (both 27.0.0).

## Which columns are there

```sh
curl 'localhost:9200/_cat/shards?help'
```

```
index                       | i,idx                   | index name
shard                       | s,sh                    | shard name
prirep                      | p,pr,primaryOrReplica   | primary or replica
state                       | st                      | shard state
docs                        | d,dc                    | number of docs in shard
store                       | sto                     | store size of shard (how much disk it uses)
…
get.total                   | gto,getTotal            | number of get ops
indexing.index_total        | iito,indexingIndexTotal | number of indexing ops
search.query_total          | sqto,searchQueryTotal   | total query phase ops
```

`help` lists more columns than the table shows: 175 for indices, 111 for shards and 93 for nodes (31.0.0). The others appear when `h` names
them. They are [OpenSearch's](#what-each-shard-did), in its order.

A column that does not exist is left out of the table, as in OpenSearch (27.0.0; a 400 before). A script that takes a table apart by position should ask for `format=json`, where each value has its
name.

## Answers in YAML

`format=yaml`, or the header `Accept: application/yaml`, gives any answer in YAML, not only a table (27.0.0):

```sh
curl 'localhost:9200/_cat/indices?h=index,dc&s=index&limit=2&format=yaml'
```

```yaml
---
- dc: "120"
  index: "devices"
- dc: "8000"
  index: "sensors-2026.12.22"
```

`human` puts a readable form beside each size and time:

```sh
curl 'localhost:9200/devices/_stats/store?human&format=yaml&filter_path=_all.primaries'
```

```yaml
---
_all:
  primaries:
    store:
      reserved: "0b"
      reserved_in_bytes: 0
      size: "11.6kb"
      size_in_bytes: 11972
```

## Thousands of indices

A table of every index gets slow to make and to read. `_list/indices` and `_list/shards` (25.4.0) answer with a page of it:

```sh
curl 'localhost:9200/_list/indices?h=index,dc&size=2'
```

```
sensors-2026.12.21 7900
sensors-2026.12.22 8000
next_token MTc5ODI3MjIwMDA1MHxzZW5zb3JzLTIwMjYuMTIuMjI=
```

Send the token as `next_token` for the next page; the last page has `null`. The oldest index comes first, with `sort=desc` the
newest. An index made or deleted between two pages moves none of the others.

| | Page without `size` | `size` |
|---|---|---|
| `_list/indices` | 500 indices | 1 to 5,000 |
| `_list/shards` | 2,000 copies | 2,000 to 20,000 |

They take the parameters above. `s` sorts the rows of a page, and `format=json` puts them beside `next_token`, under `indices` or
`shards`.

## What each shard did

Every copy of a shard counts its work from the start of its node (31.0.0). Which index is written to, and which one is read?

```sh
curl 'localhost:9200/_cat/indices?v&h=index,indexing.index_total,search.query_total,search.query_time,get.total&s=search.query_total:desc'
```

```
index indexing.index_total search.query_total search.query_time get.total
shop                  1204              88210             41.7s       912
logs               9310022                 37               1.2s         0
```

A column with `pri.` in front, such as `pri.indexing.index_total`, counts the primaries alone. `_stats` has the same figures as JSON, and
`level=shards` shows them for each copy:

```sh
curl 'localhost:9200/shop/_stats/search,merge?level=shards'
```

| You see | It means |
|---|---|
| `search.query_time` divided by `search.query_total` | what a search takes on one shard |
| `search.scroll_current`, `search.point_in_time_current` | contexts that are open now, and hold segments on disk |
| `indexing.index_failed` | version conflicts |
| `merges.total_time` | what writing costs after the write |
| `translog.operations` in `_stats` | writes that a restart would replay |

`request_cache.hit_count` beside `request_cache.miss_count` says how often the [request cache](../aggregations/#the-same-question-again)
had the answer. `query_cache`, which Edgewit does not have, is always zero.

## Questions they answer

| Question | |
|---|---|
| Which index takes the most space? | `_cat/indices?v&s=store.size:desc` |
| Which index is the newest? | `_cat/indices?v&h=index,cds&s=cd:desc` |
| Which shards are not started, and where are the others? | `_cat/shards?v&s=state:desc,index` |
| Which node works hardest? | `_cat/nodes?v&h=name,cpu,load_1m,heap.percent,disk.used_percent&s=cpu:desc` |
| How full is each disk? | `_cat/allocation?v&s=disk.percent:desc` |
| Which snapshots are there? | `_cat/snapshots/my-backups?v&s=end_epoch:desc` |

All of the `_cat` APIs are in the [compatibility tables](../../reference/compatibility/).

## Disk space that points in time hold

Deleted documents and merged segments leave the disk when no open [point in time](../../reference/compatibility/) reads them any more.
`_cat/pit_segments` lists what is still held, for all points in time or for the ones you name (25.11.0):

```bash
curl "http://localhost:9200/_cat/pit_segments/_all?v&h=index,shard,prirep,segment,docs.count,size"
# index shard prirep segment docs.count   size
# logs  0     p      _0            1200 88.4kb

curl "http://localhost:9200/_cat/pit_segments?v" -H 'content-type: application/json' \
  -d '{"pit_id": ["ZWRnZXdpdC1waXQ6MQ"]}'
```

`DELETE /_search/point_in_time/_all` lets go of them.
