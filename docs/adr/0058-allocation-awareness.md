# 0058. Allocation awareness: spread a shard's copies over zones

Status: accepted. Spec §5 (cluster mode). Builds on ADR 0022 (allocation), ADR 0055 (moves off nodes a copy may not
stay on) and ADR 0057 (filters). Part 2 of milestone C8 ("filters, awareness, explain, reroute") of the clustering
plan.

## Context

A cluster spread over racks or availability zones survives losing one only if no zone holds every copy of a shard.
OpenSearch does this with allocation awareness: nodes carry `node.attr.zone`, and
`cluster.routing.allocation.awareness.attributes: zone` spreads each shard's copies over the zones. Edgewit
allocated by count only, so a primary and its replica could share a zone.

## Decision

- **Settings.** `cluster.routing.allocation.awareness.attributes` (comma-separated or a JSON array) and
  `cluster.routing.allocation.awareness.force.<attribute>.values` are cluster settings. They travel in the metadata
  (`Metadata.awareness`), so every node allocates the same.
- **The rule is OpenSearch's awareness decider.** For each attribute, a copy may be on a node only if the node has
  the attribute and, counting this copy, nodes with the node's value hold at most `ceil(copies / values)` of the
  shard's copies, where `copies` is the replicas plus one and `values` the distinct values of the live data nodes
  the cluster filters allow, plus the forced values. Copies on nodes that are not live and the copy a move leaves
  do not count, as OpenSearch counts started and initializing copies.
- **Where it applies:** a new primary or replica, a count-balancing move, and ADR 0055's moves: a copy past its
  value's share moves off, one at a time and replicas first, to a node where it fits. With no such node it stays.
- **Version gate.** Older nodes would allocate without awareness, so it applies only once every member runs 3.19.0
  or later.

## Consequences

- With zones `z1` and `z2` and one replica, each zone holds one copy of every shard; setting awareness on a cluster
  that already has copies moves them until it does.
- With `force.zone.values: z1,z2` and only `z1` up, replicas stay unassigned (`yellow`) instead of filling `z1`,
  so `z1` is not overloaded when `z2` fails; they are allocated once `z2` nodes join or the forced values go.
- While a replica waits for a forced value, the count balancer does not run (it waits for every shard to have its
  copies, ADR 0024); moves off full disks and filtered nodes still do.
- **Divergences:** `index.auto_expand_replicas: 0-all` does not lift awareness (Edgewit does not expand replicas in a
  cluster); the `search_only` replica count and weighted routing are not supported. `include_defaults` does not
  list the awareness settings.
