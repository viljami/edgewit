---
title: Upgrading to 6.0
description: What Edgewit 6.0 changes to match OpenSearch, and what to check before you move a 5.x node.
---

Edgewit 6.0 makes cluster settings work that 5.x accepted and ignored. Nothing changes on disk, nothing has to be
reindexed, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

Check two things first:

```sh
curl 'localhost:9200/_cluster/settings?flat_settings=true'
curl 'localhost:9200/_cluster/health?filter_path=active_shards,unassigned_shards'
```

- **A setting you once set starts to work.** Look for these in the first answer, and remove the ones you do not want by
  setting them to `null`:

  | Setting | What it does from 6.0 |
  |---|---|
  | `cluster.blocks.read_only`, `cluster.blocks.read_only_allow_delete` | Refuses writes with a 403 |
  | `action.destructive_requires_name` | Refuses `DELETE /logs-*` with a 400 |
  | `cluster.max_shards_per_node` | Limits the shards of open indices |
  | `cluster.routing.allocation.enable`, `cluster.routing.rebalance.enable` | Can keep replicas unassigned and copies where they are |

- **A node takes at most 1000 shard copies**, as in OpenSearch: `cluster.max_shards_per_node` times the data nodes. The
  second answer adds up to what you have. Existing indices stay and work above the limit; a new index, more replicas or
  an opened index gets a 400 `validation_exception`. Raise the setting if you need more.
- **`indices.recovery.max_bytes_per_sec` is refused** with a 400. Take it out of your scripts. A value set in 5.x is
  ignored. (It works since 32.0.0.)

In a cluster, the blocks set as `transient` and the two `cluster.routing.*.enable` settings apply once every node runs
6.0.

[Configuration](../../guides/configuration/#protect-a-node-from-its-clients) shows how to use them.
