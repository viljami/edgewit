# 0127. Giving up on silent nodes

Status: accepted. Spec §3 (cluster mode). Builds on ADR 0022 (cluster mode) and ADR 0023 (replicas).

## Context

A node whose process ends refuses connections, and requests to it fail at once. A node whose network is gone says
nothing. The cluster counts it as gone after 5 seconds, but requests already sent to it went on waiting for their own
timeouts (issue 303): 30 seconds for a write on its way to a replica, 120 for a search or a forwarded request. Every
later write to that shard queued behind the first. A primary that was itself cut off held each write for 30 seconds and
then 30 more for a cluster manager it could not reach, one write after the other.

## Decision

- **A request to a node ends when the cluster state says the node left.** This holds for writes and refreshes on their
  way to a replica, searches, `_cat/shards` and every forwarded request. The timeouts stay for nodes that count as live.
- **A primary that has not heard from the cluster for 5 seconds stops waiting for its replicas,** half a second after
  sending, and does not wait for the manager to take one out of sync. The write fails with 503.
- **Any other request of a node that is cut off ends when the node it was sent to leaves a probe unanswered** (added
  in 7.6.0, issue 327). A node cut off from everyone never learns that the others left, so its searches and forwarded
  requests waited 120 seconds. After 5 seconds without the manager it probes the node it waits for, once a second, and
  gives up when no answer comes within 2 seconds. A node at work on a long search answers the probe, so an election
  does not end the search. This holds for pages of a scroll or a point in time, `_validate/query` and the change feed
  too.
- **A node that joins gives up on a manager that leaves a probe unanswered** (added in vNEXT, issue 530). While the
  others elect a manager, one of them may still name the silent one, and the request to join it waited 30 seconds. A
  node elected in that time did none of the manager's duties, so nothing counted the silent node as gone.
- **Contact is what Raft already measures:** for the manager the last answer from a majority of the nodes that elect
  it, for any other node the last message from the manager.

## Why no write is lost

Giving up is only ever a failure. A write is acknowledged when every in-sync replica has it, or once the cluster
manager has recorded that a replica which does not is no longer in sync. A request given up on counts as a replica that
does not have it, as a timeout did before. A replica that applied the write after all is out of sync and is recovered.

## Consequences

- A write that meets a silent replica takes about 5 seconds instead of 30, and the queue behind it moves on.
- While the cluster has no manager for longer than 5 seconds, a primary refuses a write that a replica does not answer
  within half a second. Taking that replica out of sync needs the manager anyway.
- A cut-off primary refuses writes in seconds. A client that retries on another node then reaches the new primary.
- A forwarded request that was given up on may still have been carried out, as after a timeout. The 503 says that the
  node left before it answered.
- A node that is alive but silent for 5 seconds loses the requests it was working on, as it lost its shards before.
