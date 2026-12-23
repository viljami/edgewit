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
| `format=json` | the rows as JSON, for a program |

`bytes=mb` and `time=s` show sizes and times in one unit, on the APIs that have any.

## Which columns are there

```sh
curl 'localhost:9200/_cat/shards?help'
```

```
index  | i,idx                 | index name
shard  | s,sh                  | shard name
prirep | p,pr,primaryOrReplica | primary or replica
state  | st                    | shard state
docs   | d,dc                  | number of docs in shard
store  | sto                   | store size of shard (how much disk it uses)
ip     |                       | ip of node where it lives
id     |                       | unique id of node where it lives
node   | n                     | name of node where it lives
```

Some columns are shown only when `h` names them: `creation.date` and `creation.date.string` of `_cat/indices`, and `id` of
`_cat/nodes` and `_cat/shards`.

OpenSearch has more columns, such as those about its caches and its JVM. Edgewit answers a column it does not have with a
400 that names it, so a script finds out at once.

## Questions they answer

| Question | |
|---|---|
| Which index takes the most space? | `_cat/indices?v&s=store.size:desc` |
| Which index is the newest? | `_cat/indices?v&h=index,cds&s=cd:desc` |
| Which shards are not started, and where are the others? | `_cat/shards?v&s=state:desc,index` |
| How full is each disk? | `_cat/allocation?v&s=disk.percent:desc` |
| Which snapshots are there? | `_cat/snapshots/my-backups?v&s=end_epoch:desc` |

All of the `_cat` APIs are in the [compatibility tables](../../reference/compatibility/).
