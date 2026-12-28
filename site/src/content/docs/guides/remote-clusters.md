---
title: Connecting clusters
description: Search the clusters of many sites from one place, and keep live copies of their indices, with OpenSearch's cross-cluster search and replication.
---

A site keeps its data on its own Edgewit, and a central cluster searches every site or keeps a copy of what matters. Both
use OpenSearch's settings and endpoints. The other side is always Edgewit: its nodes do not speak OpenSearch's transport
protocol.

These examples have no credentials, like those of [Running a cluster](../clustering/). With security on, add
`-u name:password`.

## Name the remote cluster

A cluster names another by the transport addresses (port 9300) of some of its nodes. With `skip_unavailable`, a site
that is offline is left out of a search instead of failing it:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '{
  "persistent": {"cluster.remote.edge-1.seeds": ["10.0.0.7:9300"], "cluster.remote.edge-1.skip_unavailable": true}
}'
curl -s localhost:9200/_remote/info
```

`_remote/info` asks each seed whether it answers and reports the remote as `connected` when a node of a formed
cluster does.

Both sides must run as clusters: a single device is a cluster of one, with itself in `cluster.initial_cluster_manager_nodes`. With transport TLS, the
clusters must trust each other's certificate authority.

## Search across clusters

A search names a remote cluster's indices as `alias:index`, and the alias may be a pattern:

```sh
curl -s -XPOST 'localhost:9200/logs-*,edge-*:logs-*/_search' -H 'content-type: application/json' -d '{
  "size": 10, "sort": [{"@timestamp": "desc"}], "aggs": {"hosts": {"terms": {"field": "host"}}}
}'
```

- **Results are merged as in one cluster,** so sorts, totals and `terms` counts are exact across sites.
- **Remote hits** name their index `edge-1:logs-2026.12`. `_clusters` counts the clusters that answered and the ones
  skipped.
- **Permissions:** each site checks the user with its own roles, mapped from the user's name and backend roles, so a
  site decides what the central cluster may read.
- **`_count` and `_msearch`** reach remote clusters the same way: `GET logs-*,edge-*:logs-*/_count` counts every site.
- **Not yet across clusters:** `collapse`, `top_hits`, scroll and point in time.

## Copy an index

Cross-cluster replication keeps a live, read-only copy of a site's index in the central cluster. With the site named as
a remote cluster, start a follower index:

```sh
curl -X PUT localhost:9200/_plugins/_replication/edge-1-logs/_start -H 'content-type: application/json' -d '{
  "leader_alias": "edge-1", "leader_index": "logs"
}'
curl -s localhost:9200/_plugins/_replication/edge-1-logs/_status
```

The follower is created with the leader's mappings and copies its documents (`BOOTSTRAPPING`), then replays every
later write and delete about once a second (`SYNCING`). A site that goes offline is caught up when it returns. Writes
to the follower are refused until `_stop` makes it an ordinary index; `_pause` and `_resume` hold and restart the
replay. With security on, the site checks the user who started the replication with its own roles. A site of any size
can be followed: the node the central cluster reaches reads each shard from its primary.

The follower takes the leader's shards, replicas, refresh interval and analyzers. Give it settings of its own with
`settings` in the `_start` body, or later:

```sh
curl -X PUT localhost:9200/_plugins/_replication/edge-1-logs/_update -H 'content-type: application/json' -d '{
  "index.number_of_replicas": 2, "index.refresh_interval": "30s"
}'
```

Each `_update` replaces the settings before it: one you leave out goes back to the leader's value.

## Copy every index that matches

An auto-follow rule starts a follower for each index of a site that matches a pattern, those it has and those it creates
later:

```sh
curl -X POST localhost:9200/_plugins/_replication/_autofollow -H 'content-type: application/json' -d '{
  "leader_alias": "edge-1", "name": "edge-1-logs", "pattern": "logs-*",
  "follower_index_pattern": "edge-1-{{leader_index}}"
}'
curl -s localhost:9200/_plugins/_replication/autofollow_stats
```

The cluster manager asks the site for matching indices at once and then every 30 seconds, and starts a follower for
each new one. `settings` in a rule go to every follower it starts. `DELETE` with `leader_alias` and `name` removes the rule; the followers it started keep replicating.

## Watch the replication

`GET /_plugins/_replication/follower_stats` on the central cluster shows each syncing follower's changes read and
written, failures and checkpoints; `GET /_plugins/_replication/leader_stats` on a site shows what its followers took
from it.
