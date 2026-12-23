# 0131. The memory limit for writes between nodes

Status: accepted. Extends ADR 0120. Spec §4 (node and cluster APIs), §5 (`_bulk`), §6 (configuration).

## Context

ADR 0120 limits the document writes a node takes from its clients. In a cluster a node also gets writes that other
nodes forward because it holds the primary, and those were not counted. When one node holds every primary, it gets the
writes of all clients of all nodes. With three nodes of 1 GB and 200 clients that each sent a 5 MB `_bulk`, that node
was killed by the kernel.

Three things used the memory: no limit on forwarded writes; copies of each document on the way (the parsed operations
of a bulk, its body per node, the records for the replicas); and freed memory, which mimalloc 3 keeps for a second
before it returns it.

## Decision

- **The node that holds the primary counts what other nodes send it**, as OpenSearch's `primary` stage does, together
  with what its own clients send, against the same `indexing_pressure.memory.limit`. Past the limit it refuses the
  request before any of it is written, with OpenSearch's error ("rejected execution of primary operation […]").
- **The refusal reaches the client per item.** The node that split a `_bulk` answers 200 with a 429 for each operation
  that a full node refused; the others are written. A write of one document gets the 429 itself.
- **A forwarded write is let in when the node works on no other**, even past the limit. The limit of the node its
  client asked has let it through, and with different amounts of memory per node it could otherwise never be written.
- **Edgewit's own bulks are sent again**, for up to a minute, as after a primary moved: no client is there to do it.
- **A replica never refuses.** What a primary accepted is written to every copy, or the copy is taken out of the
  in-sync set as before. What a replica holds is not counted, so `replica` stays 0 in the stats.
- **No document is copied on the way.** A bulk's operations are slices of its body, and a primary serializes the
  records for its replicas from where they are. The messages between nodes are byte for byte the same, so nodes of
  different releases work together during an upgrade.
- **The image sets `MIMALLOC_PURGE_DELAY=10`**: freed memory goes back to the system after 10 ms, mimalloc 2's default,
  not after 1000. Three nodes of 512 MB with the load above lost a node with the default; with 10 all five runs kept
  every node, with at most 441 MB in use. Indexing small documents took 15.7 s instead of 14.7 s on average, with runs
  of one setting up to 1.9 s apart. `#![forbid(unsafe_code)]` rules out setting it from the program, so whoever runs the
  binary without the image sets the variable.

## Consequences

- Three nodes of 512 MB or 1 GB answer 200 bulks of 5 MB with 200 or 429, all stay up, and every acknowledged document
  is on them. CI runs both.
- During an upgrade, a node of an older release answers its client with the 429 of the full node for the whole bulk,
  also when other nodes have written their part. Sending it again is safe for operations with an `_id`.
- **Documented divergences.** OpenSearch counts replica writes and refuses them past 1.5 times the limit; Edgewit does
  not count them. OpenSearch counts the primaries on the node a client asked again as `primary`; Edgewit counts those
  bytes once.
- The parts of a search that other nodes ask for wait in the queue of ADR 0125 but are not refused (they are since
  ADR 0139).
