---
title: Can you adopt Edgewit?
description: If you already run OpenSearch, which of its jobs Edgewit can take today, which it cannot, and how to try it without risk.
---

If you already run OpenSearch, Edgewit can take some of its jobs today and not others. Most teams should start with
Edgewit beside OpenSearch, not instead of it.

## By what you use it for

| You run | Edgewit today | What decides it |
|---|---|---|
| Logs or metrics on many small sites | Yes | One program and a few hundred MB of memory per site. A rule can [forward everything](../../guides/forwarding/) to your central OpenSearch |
| OpenSearch in developers' tests | Yes, for what it supports | Starts in a moment. A request it does not support gets an error, not a wrong answer |
| A small central log cluster | Try it beside your own first | [Replicas and failover](../../guides/clustering/), [data streams](../../blog/data-streams/), index policies and [upgrades without downtime](../../guides/upgrading-a-cluster/) are there |
| Search in an application | If your searches need no scripts | [Analyzers](../../guides/custom-analyzers/), synonyms, `function_score`, `nested` and version-checked writes work, and [scripts](../../guides/scripts/) in updates (35.1.0); Painless in queries does not |
| Alerts from logs | Yes | [Monitors](../../guides/alerting/) with OpenSearch's API over searches, buckets (10.0.0) and single documents, alone or together (23.5.0), and PPL queries (30.2.0) |
| Security analytics | With rules you bring | [Detectors](../../guides/security-analytics/) hold new documents against Sigma rules (25.10.0). Correlation rules say which findings belong together. No rules come with it, and no threat intelligence |
| Vector or semantic search | For thousands to some hundred thousand vectors on a shard | [Vector search](../../guides/vector-search/) is exact and needs no memory of its own (12.1.0). The vectors come from a [model](../../guides/semantic-search/), also [inside Edgewit](../../guides/models-inside-edgewit/) (22.7.0), or you bring them. For millions, use OpenSearch |
| Many terabytes in one cluster, or hundreds of nodes | Not tested | We [have not measured](../../reference/benchmarks/#how-much-data) Edgewit at that size. OpenSearch [runs there today](https://docs.aws.amazon.com/opensearch-service/latest/developerguide/petabyte-scale.html) |

The [compatibility page](../../reference/compatibility/#not-supported-yet) lists the missing features, and its [table of
the API](../../reference/compatibility/#api-parity) every request that Edgewit does not answer.

## Try it without risk

1. **Copy one index.** Edgewit [reads it from your OpenSearch](../../guides/moving-from-opensearch/) over HTTP. Your OpenSearch does
   not change.
2. **Point one dashboard at it.** [Grafana, OpenSearch Dashboards and the client libraries](../../guides/clients/) connect as they
   do to OpenSearch.
3. **Look for refusals.** A request that needs something Edgewit lacks answers 400 and names it.
4. **Send it live data** beside OpenSearch: many log shippers can write to two places.

To go back, stop. To move data the other way, OpenSearch's own `_reindex` reads from Edgewit.

## Before production

- Edgewit is young and has one maintainer. Read [what is supported](../../project/support/) and what is not.
- Take [snapshots](../../guides/backups/) on a schedule, and restore one as a test.
- Run at least three nodes if you need the data while a machine is down.
