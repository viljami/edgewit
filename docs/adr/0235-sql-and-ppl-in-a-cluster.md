# 0235. SQL and PPL in a cluster

Status: accepted. Spec §5. Continues ADR 0046 to ADR 0050 and ADR 0094.

## Context

A statement ran as searches on the node's own engine, so a cluster refused `_plugins/_sql` and `_plugins/_ppl`: a node would have
answered from its own shards alone.

## Decision

- **A statement's searches go the way of `_search`.** The language turns a statement into search bodies as before; each now runs through the
  function that `_search` runs through, here or over the nodes. Routing to copies, `dfs`, restricted users and failed shards need no
  second implementation, and any node answers any statement.
- **The columns come from the cluster state,** not from the shards at hand: the mappings of the indices, less what the user's roles hide.
- **A cursor is a scroll over the nodes** (ADR 0094). It names its scroll, whose id names the node that opened it, so any node passes
  a cursor on to that node. When that node is gone, so is the cursor: the plugin's 404 for one that expired.
- **An error of a search** is read from its answer: the cause that `root_cause` names when all shards failed.

## Consequences

- A statement with `GROUP BY` asks for a page of groups at a time, and each page is a search of its own. In a cluster under writes, two
  pages may see different documents, as they do on one node.
- `fetch_size` counts all rows it finds: `total` with a `LIMIT` above 10,000 is now the rows there are, not 10,000. The pages of a
  statement with `_id` or `_index` show them; before, they were `null`.
- Each page and each search takes a turn of its own in the node's search pool, where a statement took one for all.
