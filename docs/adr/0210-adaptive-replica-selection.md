# 0210. The copy that is likely to answer first

Status: accepted. Spec §4 and §6. Builds on ADRs 0024, 0125 and 0137.

## Context

A search without a `preference` read the copies of a shard in turn. On a cluster of unequal machines, or while one node
merges, backs up or serves a heavy search, every third search then waits for the slowest node although two others hold
the same documents. OpenSearch calls its remedy adaptive replica selection and has it on by default
(`cluster.routing.use_adaptive_replica_selection`).

## Decision

- **OpenSearch's formula** (from C3, Suresh et al., NSDI 2015). For each node it asked, a coordinating node keeps averages
  of the queue `q`, the service time `s` and the response time `r`, in which the newest answer weighs 0.3. With `o`
  searches under way there and `n` nodes that hold shards, the rank is `r - s + (1 + o·n + q)³ · s`, and the lowest wins.
  The cube is what keeps searches off a node whose queue grows.
- **A node nothing is known about comes first,** in turn, so each is measured once. Asked and yet to answer, it comes last:
  OpenSearch keeps it first, and a node that hangs then gets every search until it is known to be gone. The losers' averages move halfway to
  the winner's, so a node that was slow is tried again.
- **The shards a search has already given a node count as under way there,** so a search of many shards spreads over nodes
  that are as fast.
- **Times are per shard.** Edgewit asks a node once for all its shards of a search, OpenSearch once for each. The time of
  an answer is divided by the shards in it.
- **A node says how busy it is in a header** of its answer, `x-edgewit-load: <service time in ns>,<queue>`. An older node
  sends none, and its whole response time counts as service time. The messages stay as they are.
- **Only searches without a `preference`** choose this way.
- `_nodes/stats` shows the averages as `adaptive_selection`.

## Consequences

- Each coordinating node learns for itself. Nothing is stored, and a restarted node starts anew.
- `GET /{index}/_doc/{id}`, `_mget` and the parts of a scroll or a point in time choose as before.
- A node alone has one copy of each shard: the setting is accepted and changes nothing, and `adaptive_selection` is empty.
