# 0120. A memory limit for document writes

Status: accepted. Spec §4 (node and cluster APIs), §5 (`_bulk`), §6 (configuration).

## Context

Nothing limited how many writes a node took at once. 200 clients that each sent a 5 MB `_bulk` at the same moment got
a node with 512 MB killed by the kernel, and every index on it was gone until it restarted. ADR 0103 gave searches a
memory limit; writes had none.

OpenSearch counts the bytes of the writes in flight (indexing pressure) and refuses one that would take them past
`indexing_pressure.memory.limit`, 10% of the heap, with a 429 `rejected_execution_exception`.

## Decision

- **The node a client asks counts the body bytes of document writes**: `_bulk`, `_doc`, `_create` and `_update`, from
  the request's headers (its `Content-Length`) until its answer. A write that would pass the limit is refused with
  OpenSearch's status, error type and text before any of it is written.
- **A body without a length** (chunked) counts as it arrives. A `_bulk` refused part way keeps the batches written
  before, as any long bulk that fails does (ADR 0007).
- **What a pipeline splits a document into counts too** (`split_document`, ADR 0184), from the split until the answer. A
  small body can become many times its size. When there is no room the document gets the 429, not the whole `_bulk`.
- **Documents that wait for an index's writer count by their size.** The writer's library lets 10,000 wait, however large, and a value
  is kept with its path, so a document can be hundreds of times its source: a `_bulk` of 4 MB with long paths in a
  `flat_object` stopped a node with 3 GB. Now a write waits while those before it take more than the writer's memory. A `_bulk` of
  16 MB that makes 2.4 GB of paths needs 350 MB.
- **A refused body is read to its end and thrown away.** A client that is still sending would otherwise see a closed
  connection instead of the 429.
- **The limit is `indexing_pressure.memory.limit`**, under OpenSearch's name in the configuration file, as
  `EDGEWIT_INDEXING_PRESSURE__MEMORY__LIMIT` or as the variable OpenSearch's image takes: a percentage of the node's
  memory (as ADR 0103 finds it) or a size, 10% by default. As in OpenSearch it is read when the node starts:
  `_cluster/settings` shows it among the defaults and refuses to change it.
- **It is outside the users and roles**, whose check of a `_bulk`'s items reads the body into memory.
- **`_nodes/stats/indexing_pressure`** has OpenSearch's shape: the bytes in flight, the bytes since the start, the
  refusals and the limit.

## Consequences

- One node with 512 MB answers those 200 bulks with 200 or 429, stays up, and holds every document it acknowledged.
- One request larger than the limit is always refused, as in OpenSearch: on a node with less than 1 GB that is a body
  below the 100 MB of `limits.max_body_bytes`. Before, a long `_bulk` was read piece by piece and accepted.
- **Documented divergences.** OpenSearch counts each operation's source and about 240 bytes of its own; Edgewit counts
  the body. OpenSearch parses a bulk before it counts it, so a malformed one past the limit gets a 400 there and a 429
  here. The bytes that `_reindex`, `_update_by_query` and `_delete_by_query` write are not counted.
- **Not covered: what the nodes of a cluster send each other.** Only the node a client asked counts a write, so
  `primary` and `replica` are 0 in the stats, and a node that gets forwarded writes and replica copies from the others
  can still run out of memory: in a test with three nodes of 1 GB and 200 bulks of 5 MB, one did. That needs changes
  to the write path of the cluster and follows on its own, as does a limit on waiting searches.
