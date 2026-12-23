# 0111. Requests wait for a cluster manager

Status: accepted. Spec §3 (cluster mode). Builds on ADR 0022 (cluster mode) and ADR 0061 (the manager's task queue).

## Context

A request that only the cluster manager can carry out, such as creating an index, answered 503 at once when no manager
was elected (issue 291). That is the moment after the nodes start, when scripts and log shippers send their first
requests, and the moment after a manager is lost. OpenSearch waits for a manager for up to `cluster_manager_timeout`,
30 seconds by default. Edgewit took that parameter on some routes, ignored it, and refused it on others.

## Decision

- **A request for the manager waits until one takes it,** for up to `cluster_manager_timeout` (`master_timeout` is its
  older name). Then it answers OpenSearch's 503 `cluster_manager_not_discovered_exception`, whose reason is null.
  `0` and `-1` do not wait, as in OpenSearch.
- **It is sent again only when it cannot have changed anything:** there was no manager, the node believed to be the
  manager could not be connected to, or that node answered that it is not the manager. A manager that loses its
  election while it makes the change says so too when Raft refused the change before writing it to its log, and puts
  its own metadata back (amended in 7.2.2, issue 393; before, that answered 503; the cluster's first change is put back
  too since vNEXT, where the request sent again could answer that the index exists). A change that was in Raft's log may
  still be committed by the next manager, so it answers 503 and is not sent again. A request that was sent and got
  no answer is never sent again; it answers 503 as before, because the change may have been made.
- **It waits before it takes the lock on metadata changes and before it joins the manager's queue,** so it holds up no
  other request. It keeps its body in memory meanwhile, within `limits.max_body_bytes`.
- **One layer reads the parameter for every such route,** on a single node too, and takes it off the request: it is
  accepted and checked where OpenSearch accepts it. The plugins' routes and the voting exclusions keep their own
  parameter checks, as in OpenSearch. The layer covers reads of the cluster state too, whose timeout is checked and
  otherwise changes nothing (amended in 7.6.0, issue 315; before, many answered 400).
- **The node's own background work does not wait.** It fails and comes back on its next round, as before.
- **A write whose new fields cannot be mapped for want of a manager answers 503** `cluster_block_exception`, on its own
  and as a `_bulk` item, so clients send it again (amended in 4.1.0, issue 302; before, it answered 400 and log
  shippers dropped the document). Only a mapping the manager refuses is the document's fault and answers 400.

## Consequences

- Nothing changes in the cluster state, on disk or between nodes, so nodes of the last release can take part.
- Divergences: reads that any node answers from its own state (`_cluster/health`, `_cat`, `GET /{index}`) still answer
  at once without a manager, where OpenSearch waits and then fails. The timeout covers finding a manager, not the time
  in its queue. The security API's changes do not wait. A write with new fields does not wait for a manager either, and
  answers `cluster_block_exception` also when the manager could not commit the mapping in time, where OpenSearch says
  `process_cluster_event_timeout_exception` (503 too).
