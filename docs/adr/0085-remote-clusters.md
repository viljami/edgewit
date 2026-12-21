# 0085. Remote clusters

Status: accepted. Spec §3 (`GET /_remote/info`). Builds on ADR 0022 (cluster mode and its transport). Milestone C12
("cross-cluster search") of the clustering plan, part 1.

## Context

OpenSearch names other clusters with the dynamic cluster settings `cluster.remote.<alias>.*`: `seeds`, the transport
addresses of some of its nodes (sniff mode), or one `proxy_address` (proxy mode), and `skip_unavailable`. A search of
`alias:index` then runs on that cluster, and `GET /_remote/info` reports each remote and whether it is connected.
Cross-cluster search needs the remotes first.

## Decision

- **A remote is another Edgewit cluster, reached at its transport.** Edgewit's transport is its own HTTP protocol,
  not OpenSearch's, so a remote is an Edgewit cluster. A device that should be searched from elsewhere runs as a
  cluster of one. Seeds are transport addresses, as in OpenSearch, and this cluster's transport client reaches them:
  with transport TLS the remote must accept this cluster's certificates, so the clusters share a certificate
  authority or trust each other's.
- **The settings are cluster settings** kept, published and checked like the others, with OpenSearch's messages; a
  setting of a remote that has no address is refused, as OpenSearch refuses it.
- **`_remote/info` asks, it does not hold connections.** Edgewit's transport opens connections per request, so there
  is no pool to report. Each call asks every seed (or the proxy address) for its hello, with a short timeout, and a
  remote is `connected` when a node of a formed cluster answers; `num_nodes_connected` counts those, up to OpenSearch's
  default of 3 connections per cluster. A node outside a cluster has no transport client and lists every remote as
  not connected.

## Consequences

- `_remote/info`, and the settings Dashboards and scripts write, work against Edgewit.
- Searching `alias:index` comes next, on the same settings.
- A slow or absent seed makes `_remote/info` take up to two seconds per seed.
