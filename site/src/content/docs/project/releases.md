---
title: Releases
description: What each Edgewit version brought, from 2.0 to today, and which upgrades need your attention.
---

Edgewit follows [semantic versioning](https://semver.org/). A major version changes something an existing client or
configuration relies on, and has an upgrade page. A minor version adds, a patch repairs. A release is made when its
first change is ready, so there are many of them.

| Major version | Released | What changed for existing users | Upgrade |
|---|---|---|---|
| **6** | 22 December 2026 | Cluster settings that did nothing now protect the cluster; a limit of 1000 shard copies for each data node | [Upgrading to 6.0](../upgrading-to-6/) |
| **5** | 22 December 2026 | A `nested` query matches within one object | [Upgrading to 5.0](../upgrading-to-5/) |
| **4** | 22 December 2026 | The first write to a missing index creates it | [Upgrading to 4.0](../upgrading-to-4/) |
| **3** | 19 December 2026 | Security on by default, the 2.x token removed, `dynamic: true` by default | [Upgrading to 3.0](../upgrading-to-3/) |
| **2** | 17 December 2026 | The first release of today's Edgewit | |

Every change since 3.45 is in the [changelog](https://github.com/viljami/edgewit/blob/main/CHANGELOG.md).

## 6.x

| Version | New |
|---|---|
| vNEXT | [Rules that copy an index to a central OpenSearch](../../blog/edge-to-opensearch/) |
| vNEXT | [Data streams](../../blog/data-streams/): one name for new documents, over hidden indices that roll over and expire by policy. Reading an alias of a closed index is a 400, as in OpenSearch, no longer an answer without that index |
| 6.0.1 | `highlight` marks a `keyword` value whole |
| **6.0** | [Settings that protect a cluster](../../blog/settings-that-hold/): read-only blocks, names for destructive requests, a shard limit, and a say in which copies are allocated and rebalanced |

## 5.x

| Version | New |
|---|---|
| 5.2.0 | `terms` on a `keyword` field of 100,000 values takes 1.3 s on a million documents, 8.2 s before. `city:(new york)` in a `query_string` finds the `keyword` value `new york`. A scroll's total is exact |
| 5.1.0 | In a cluster, the node that holds a shard refuses writes past 10% of its memory too |
| **5.0** | [`nested` queries within one object](../../blog/lists-of-objects/), `inner_hits`, the `nested` and `reverse_nested` aggregations. `terms` inside `terms`, `composite` and `multi_terms` 3 to 9 times faster on a million documents |

## 4.x

| Version | New |
|---|---|
| 4.1 | 9 more language analyzers, 30 in all. A queue of 1000 waiting searches, then a 429 |
| **4.0** | [The first write creates the index](../../blog/edgewit-4/), as `action.auto_create_index` allows. 6 more language analyzers |

## 3.x

From one secure node to clusters that search and follow each other.

### Limits, clients and languages

| Version | New |
|---|---|
| 3.58 | A 429 for document writes past 10% of the node's memory. 5 more language analyzers |
| 3.57 | 8 more language analyzers |
| 3.56 | Hidden indices and `expand_wildcards` |
| 3.55 | `fuzziness` in `match` and `multi_match`, and `match_bool_prefix` |
| 3.54 | English and Finnish analyzers. The clause limit counts the whole query |
| 3.53 | Searches stop at their `timeout`, and when their client leaves |
| 3.52 | Changes wait for a cluster manager. Mapping limits. `ignore_above`, `index: false` and `doc_values: false` work as in OpenSearch (3.52.1) |
| 3.51 | `index.max_regex_length`. CI upgrades a loaded cluster and breaks one on purpose (3.51.1) |
| 3.50 | Conditional writes: `if_seq_no`, `if_primary_term`, `retry_on_conflict` |
| 3.49 | Storage settings that log shippers send are accepted |
| 3.48 | A 429 for searches past 60% of the node's memory |

### Clusters of clusters, and finer security

| Version | New |
|---|---|
| 3.47 | `_count` and `_msearch` across clusters. Limits on clauses and terms. Replicas match the new primary after a failover |
| 3.46 | [Segment replication](../../guides/clustering/#segment-replication) |
| 3.45 | [Cross-cluster search](../../blog/one-search-many-clusters/) and [replication](../../blog/live-copies-of-every-site/). API keys, field masking, Dashboards tenants. Security, scroll, point in time and background tasks on every node of a cluster. Custom `routing` |
| 3.44 | Compliance audit: who read and changed which documents |
| 3.43 | [Faster `_bulk`](../../blog/smaller-on-disk-faster-bulk/): 96,706 documents a second in the benchmark, 52,573 before |
| 3.42 | [The change feed](../../blog/change-feed/). Data on disk 252 MiB → 138 MiB in the benchmark, together with 3.43 |
| 3.41 | [Audit logs](../../guides/audit-logs/) |

### Mappings, backups and allocation

| Version | New |
|---|---|
| 3.35 to 3.40 | Java date patterns, date and numeric detection, dynamic templates, `regexp` and `fuzzy` queries, Prometheus metrics |
| 3.24 to 3.34 | [Snapshots](../../guides/backups/): incremental, in the background, to S3, Azure and Google Cloud, on a schedule |
| 3.22 to 3.23 | A cluster state of 100 nodes and 10,000 shards stays responsive |
| 3.18 to 3.21 | Allocation filters, zone awareness, `_cluster/allocation/explain`, `_cluster/reroute` |
| 3.15 to 3.17 | Disk watermarks |
| 3.12 to 3.14 | [Sidecar plugins](../../guides/plugins/). A restarted node gets only the writes it missed |

### Ingest and query languages

| Version | New |
|---|---|
| 3.7 to 3.11 | SQL and PPL, with aggregates, cursors and functions |
| 3.6 | `_validate/query` and `_explain` |
| 3.5 | `_analyze` |
| 3.3 to 3.4 | [Ingest pipelines](../../guides/ingestion/#ingest-pipelines) with 31 processors |
| 3.2 | The tasks API: by-query and reindex requests in the background |
| 3.1 | Document- and field-level security |
| **3.0** | [OpenSearch's defaults](../../blog/edgewit-3/): security on, `dynamic: true` |

## 2.x

From one node to a cluster that Grafana and OpenSearch Dashboards run on.

| Version | New |
|---|---|
| 2.13 | OpenSearch's names for the security switches, to prepare for 3.0 |
| 2.12 | [Faster `match`, sorts and aggregations](../../blog/edgewit-opensearch-quickwit/), `multi_terms` |
| 2.11 | [`ip` and `geo_point`](../../blog/ip-geo-and-index-operations/), scroll, point in time, `composite`, close and open |
| 2.10 | Hardening after a security audit |
| 2.9 | [Users and roles](../../guides/users-and-roles/) |
| 2.8 | [mimalloc](../../blog/allocators-and-edgewit/): `_bulk` 27,416 → 52,551 documents a second |
| 2.7 | [OpenSearch Dashboards](../../blog/opensearch-dashboards-on-edgewit/) |
| 2.6 | [Grafana](../../blog/grafana-on-edgewit/) |
| 2.5 | [`query_string`, `?q=` and `dynamic: true`](../../blog/query-string-and-dynamic-mappings/) |
| 2.4 | `_reindex`, `_update_by_query`, snapshots. A single node's data moves into a cluster |
| 2.2 to 2.3 | [Clustering](../../blog/clustering-is-here/), then [rebalancing and searches on replicas](../../blog/clusters-that-grow/) |
| 2.1 | HTTPS, `_nodes/stats` |
| **2.0** | [One durable node with OpenSearch's API](../../blog/introducing-edgewit/) |

2.0 was a rebuild from scratch; nothing from before it is supported.
