# 0212. A zone goes out of service and comes back

Status: accepted. Spec §4. Builds on ADRs 0022, 0051, 0058 and 0211.

## Context

Before a zone is shut down its nodes should stop voting and searching, finish what they were asked, and leave, so that
the cluster does not find out by timeouts. OpenSearch calls it decommissioning an awareness attribute.

## Decision

- **OpenSearch's API and checks:** `PUT /_cluster/decommission/awareness/{attribute}/{value}`, `GET
  …/{attribute}/_status`, `DELETE /_cluster/decommission/awareness`. The attribute needs forced values
  (`awareness.force`), and the zone the weight 0 (ADR 0211). One zone at a time.
- **What is out is a metadata file,** `decommission.json`: the zone, its status, and when its nodes have drained. The
  cluster manager publishes it as it does the weights.
- **The manager takes one step at a time and finds it from the state alone,** so the next manager goes on where one stopped:
  1. `INIT`: a manager in the zone hands the cluster to a voter outside it (Raft's leadership transfer). The zone's nodes
     stop voting and stay learners.
  2. `DRAINING`: `delay_timeout` (120 seconds, or `no_delay`) passes.
  3. `SUCCESSFUL`: the zone's nodes are left out of the live nodes, as if they were gone. Their primaries fail over, their
     replicas wait for `delayed_timeout` and are then unassigned, as forced awareness has it. A node of the zone that asks
     to join is refused.
- **They keep receiving the cluster state,** since they are still learners. So `DELETE` brings them back at once, and they
  copy only what they missed. The manager makes them voters again.

## Consequences

- A node that is out still answers requests, by passing them on to the others. In OpenSearch it has no cluster manager and
  answers most requests with a 503.
- A request that would leave no node to vote is refused. So is one that would leave voters most of which are away: Raft
  changes the voters only with most of the old and most of the new ones, so the change would never end, and nothing else in
  the cluster state could change, not even to bring the zone back. The manager checks it again before it takes the votes, and
  the zone stays `INIT` until enough voters are here. The same holds for voting exclusions (ADR 0023). A node that stops
  just before the check still counts as here; then the cluster goes on once that node is back.
- So is a value that no node has, with a text of our own: OpenSearch's
  names the parameters of another API.
- A shard with copies only in the zone is unassigned until the zone is back, as in OpenSearch.
- There is no `FAILED` status: a step that fails is tried again.
