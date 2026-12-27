# 0397: What each node tells, tables in pages, and analyzers read again

- Date: 2026-12-27
- Changes: [ADR 0019](0019-cluster-identity-and-shards.md), [ADR 0022](0022-clustering.md)

## Context

`_nodes/usage`, `_nodes/hot_threads`, `_nodes/reload_secure_settings`, `_nodes/{node_id}/info/{metric}`, `_list` and
`_plugins/_refresh_search_analyzers` were missing. Tools for operators send them, and the last one was the only way to change
a file of synonyms without closing its index.

## Decision

- **A node is asked as `_nodes/stats` asks it.** The node that a client reaches sends the request to each node it selects and
  joins the answers; `hot_threads` joins texts.
- **`{node_id}` takes roles and addresses too**: `data:true`, `_all,ingest:false`, `coordinating_only:true`, `10.0.*`. They count
  for every request that names nodes, also `_only_nodes` in a `preference`.
- **`_nodes/usage` counts from the start of the node.** `rest_actions` has OpenSearch's names, listed with their paths from
  its 3.10.1 source in `nodes/usage/names.txt`. The node that a client reaches counts the request, unless it is a 400.
  `aggregations` counts each aggregation by the kind of its values, on each shard, as OpenSearch does; 98 cases recorded
  from it hold Edgewit to that.
- **`hot_threads` lists the threads of the operating system** by the processor time they got in the interval, from
  `/proc/self/task`.
- **`reload_secure_settings` has nothing to reload.** Edgewit reads a password file whenever it needs the password. A
  password for the keystore is answered as by an OpenSearch whose keystore has none.
- **A page of `_list` is cut before the shards are counted.** Its order is the age of the indices, then the name, and its
  token names the last one, so an index that comes or goes moves none of the others. Tokens are OpenSearch's, byte for byte.
- **`_refresh_search_analyzers` builds only analyzers with an `updateable` filter again**, on every node with a copy. A
  file that cannot be read leaves the analyzers as they were and counts as failed.
- **`_cat/shards` shows closed indices** when the path names no index, as OpenSearch does. It had left them out.

## Differences that stay

- The names that OpenSearch's plugins give their requests are not known here, so `_plugins/…` is missing in `rest_actions`, and
  so are Edgewit's own endpoints.
- A thread is shown as `name[id]` without a stack trace, `snapshots` changes nothing, and the types `wait` and `block` are a
  400. Outside Linux the list is empty.
- The analyzers in an answer are in the order of their names; OpenSearch has them in any order.
- The shards of a closed index are `UNASSIGNED`: no node has it open.

## Consequences

- Each request takes one lookup of its path and one lock for the count.
- In a cluster the file must be on every node before the refresh, as in OpenSearch.
