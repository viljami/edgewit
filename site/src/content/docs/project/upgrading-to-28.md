---
title: Upgrading to 28.0
description: In Edgewit 28.0, a query string longer than 32,000 characters or with brackets more than 200 deep is a 400, as in OpenSearch, until you raise the limit. SQL's FROM a, b reads both indices, and groups end at 10,000 rows.
---

Edgewit 28.0 takes 39 more of OpenSearch's cluster settings. Two of them limit query strings from the start, one the groups of SQL and PPL. Nothing changes on disk, and in a cluster the
nodes can be upgraded one by one.

## Long query strings

A `query_string` query, and `q` in the URL, may have 32,000 characters and brackets 200 deep. Edgewit had no such limits. A longer one is a 400 now:

```json
{"type": "parse_exception", "reason": "Query string length exceeds max allowed length 32000 (search.query.max_query_string_length); actual length: 41250"}
```

Lists of ids joined with `OR` are the usual cause. A [`terms` query](https://docs.opensearch.org/3.10/query-dsl/term/terms/) takes 65,536 of them and runs
faster. If the client cannot change, raise the limit:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' \
  -d '{"persistent": {"search.query.max_query_string_length": 100000}}'
```

To find such clients before you limit them, set `search.query.max_query_string_length_monitor_only` to `true`: the query runs, and the node logs a warning.

## Several indices in SQL

`FROM logs-1, logs-2` reads the documents of both indices, as in OpenSearch. Edgewit had paired each document of one with each of the other. To pair them, give
the tables aliases or write the join:

```sql
SELECT a.host, b.host FROM logs-1 a, logs-2 b
SELECT a.host, b.host FROM logs-1 a CROSS JOIN logs-2 b
```

## More than 10,000 groups

An answer of SQL or PPL has at most 10,000 rows, as in OpenSearch. Groups, `DISTINCT` and rows that PPL computed had passed that. A client that reads more of
them gets the first 10,000 now, until you raise [the limit](../../guides/sql/#limits-and-defaults):

```sh
curl -X PUT localhost:9200/_plugins/_query/settings -H 'Content-Type: application/json' \
  -d '{"persistent": {"plugins.query.size_limit": 50000}}'
```

## Settings that a script may have sent already

A setting that Edgewit does not know is a 400, so a script written for OpenSearch may have been sending one of [the new settings](../../guides/configuration/#cluster-settings)
and passing over the error. From 28.0 on it takes effect. Look for these three first:

| Setting | What it does |
|---|---|
| `cluster.default_number_of_replicas` | New indices get this many replicas, instead of 1 |
| `cluster.default.index.refresh_interval` | Documents may take longer to be found |
| `action.search.shard_count.limit` | A search of more shards is a 400 |

[Every setting with its default](../../guides/configuration/#cluster-settings)
