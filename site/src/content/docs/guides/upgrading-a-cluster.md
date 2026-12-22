---
title: Upgrading a cluster
description: Move a running Edgewit cluster to a new release one node at a time, without stopping writes or searches.
---

A cluster can move to the next release while it is in use. You replace one node at a time, and the others answer in
the meantime. CI does this for every change to Edgewit: it upgrades three loaded nodes from the last release and checks
that no acknowledged write is missing from any copy.

## Before you start

- **Go one release at a time.** That is the step CI tests. Read the
  [releases](../../project/releases/) in between; each new major version has its own upgrade page.
- **Have a replica of every index you need during the upgrade.** An index with `number_of_replicas: 0` cannot be read
  or written while its node restarts. Nothing is lost, but clients get errors until the node is back.
- **Take a [snapshot](../backups/).** It is the way back: from 6.1.0 on, an older release
  [refuses to start](#going-back) on data a newer one has written.
- **Give clients more than one node,** or a load balancer in front of all of them, and let them retry. A request to the
  node you are replacing fails, and writes to a shard wait or answer `503` until a replica has taken over.
- **Give documents an `_id` if clients send a bulk again.** While nodes of a release before 5.1.0 are in the cluster, a
  `_bulk` can answer 429 as a whole after a part of it was written. Sending it again writes documents without an `_id`
  twice.

## The steps

Replace the nodes one after another. These commands use the `docker-compose.yml` of
[Running a cluster](../clustering/).

1. Check that the cluster is `green`:

   ```sh
   curl -s 'localhost:9200/_cluster/health?wait_for_status=green&timeout=60s'
   ```

2. Set the new version as the image of one node, and replace that node. Its data stays in its volume:

   ```sh
   docker compose pull edgewit-1
   docker compose up -d --no-deps edgewit-1
   ```

   Without containers: stop the process, replace the binary, and start it with the same `data_dir`.

3. Wait until the node is back and the cluster is `green` again. The other nodes keep a place for its replicas for a
   minute (`index.unassigned.node_left.delayed_timeout`), so they catch up on what they missed instead of being copied
   whole. The first upgrade to 5.2.0 still copies whole the shards whose primary was on the node; later ones do not:

   ```sh
   curl -s 'localhost:9200/_cat/nodes?v'
   curl -s 'localhost:9200/_cluster/health?wait_for_status=green&timeout=60s'
   ```

4. Do the same with the next node.

Do not replace a second node before the cluster is `green`. The node you just replaced may still be missing writes, and
the one you are about to stop may hold the only complete copy.

## Going back

A node records its version in `node.json` in its `data_dir`. An older release then stops at the start and changes
nothing, as OpenSearch does:

```text
edgewit: cannot open data_dir: /data: cannot downgrade a node from version [5.3.0] to version [5.2.0]
```

- **To keep the data:** start the newer release again.
- **To go back:** start the older release with an empty `data_dir` and restore the snapshot from before the upgrade.

You can override the check by setting `version` in `node.json` to the older release. The older release may then misread
the data and lose documents, so do that only with a copy. Releases before 6.1.0 do not check.

## What is tested

The test starts three nodes of the last release with users and [transport TLS](../clustering/#securing-the-transport)
on, and stores indexes with document and segment replication, one without replicas, an index template, an alias, a
rollup, a snapshot, a user and a role. Writers and searchers keep running while each node is replaced; one of them is
killed instead of stopped. After each step it checks, through every node, that:

- each copy of each index holds exactly the documents its writers were told are stored;
- searches never failed for longer than a failover takes;
- the old release's snapshot restores, its rollup and template are there, and its users see what their roles allow.
