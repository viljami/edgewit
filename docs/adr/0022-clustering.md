# 0022. Clustering: a Raft-replicated cluster state, and primaries spread over data nodes

Status: accepted; replicas, the APIs listed under "Not in a cluster yet" and the divergences on transport TLS,
removing members, `_stats` and rollover are closed by ADR 0023. Spec §1 (non-goals), §5 (node and cluster APIs, cluster mode), §6 (cluster and transport keys).
Builds on ADR 0019 (identity and shards). Milestones C3 and C4 of the clustering plan.

## Context

ADR 0019 gave a node OpenSearch's identity and indices of several shards, all on that node. The next two milestones
of the clustering plan put several nodes together: C3 forms a cluster (discovery from seed hosts, an elected cluster
manager, a replicated cluster state, index create and delete from any node, join and leave), and C4 spreads the
primaries over the data nodes (every node coordinates, searches fan out, writes go to the primary, coordinating-only
nodes, health by OpenSearch's rules, a restarted node's shards come back). Replicas are a later milestone.

OpenSearch's own wire protocol (its transport on port 9300) is Java serialization of internal classes; speaking it
would mean reimplementing OpenSearch's internals, and no client depends on it. Only the HTTP API is the compatibility
surface. Edgewit therefore picks its own transport and consensus, and keeps every HTTP answer OpenSearch's.

## Decision

- **Consensus.** The nodes run Raft through `openraft` 0.10 (MIT/Apache-2.0, tokio, no `unsafe` in our code). The
  replicated state machine is one `ClusterState` (crate `edgewit-cluster`): the cluster uuid, the members (id, name,
  roles, attributes, transport and HTTP addresses), which members are live, the index metadata, and the allocation
  of every primary. The Raft leader is the elected cluster manager. Cluster-manager-eligible nodes are voters, every
  other node a learner, so a quorum is a majority of the eligible nodes, as in OpenSearch. The Raft log, vote and
  state are JSON files under `<data_dir>/cluster/`, written atomically.
- **Transport.** Plain HTTP/1.1 (hyper) on `transport.port` (9300), bound to `transport.host` (the host of `bind` by
  default) and published as `transport.publish_host` (by default the address that routes to the first seed host).
  Paths under `/_raft/` carry Raft messages, `/_cluster_internal/` discovery, joins, forwarded requests, the shard
  phase of searches and shard statistics. With auth enabled every transport request needs the HTTP API's token.
- **Discovery and bootstrap.** `discovery.type` is `zen` when seed hosts or initial cluster managers are set. A node
  asks the seed hosts and the members it knows who they are and who the manager is, and joins through the manager.
  When no cluster exists, the nodes named in `cluster.initial_cluster_manager_nodes` bootstrap it once all of them
  have found each other: the one with the lowest Raft id (a hash of the node id) initializes Raft with all of them,
  so the cluster forms exactly once. A node of another `cluster.name` is refused. A node keeps its Raft membership
  and state across restarts and rejoins without bootstrapping.
- **Liveness.** The manager counts a member live while its Raft heartbeats are acknowledged within 5 seconds (it
  waits 5 seconds after its election before judging), and publishes the live set when it changes. A join counts as
  live at once.
- **Metadata.** A metadata change (index create and delete, mappings, settings, aliases, templates, rollover,
  cluster settings) runs on the manager through the single-node code path, against its own catalog, under a lock;
  the manager then publishes the metadata files (`catalog.json`, `templates.json`, `cluster_settings.json`) and the
  index list as one Raft entry. Every node writes the files it receives, reloads its catalog, templates and cluster
  settings, and removes the data of deleted indices. A non-manager forwards the request to the manager and answers
  once it has applied the resulting state, so a client's next request on that node sees the change.
- **Allocation.** Allocation is deterministic and runs when an entry is applied, so every node computes the same:
  each unallocated primary goes to the live data node holding the fewest shards (lowest node id among equals), and
  stays there; without replicas its data exists only on that node. A primary whose node is not live is unassigned.
  A node opens only the shards allocated to it.
- **Coordination.** Every node serves the whole API. Single-document requests go to the node of the document's shard
  (a `POST /{index}/_doc` gets its id on the coordinating node first); `_bulk` is
  read and checked whole, so a malformed one writes nothing on any node, then splits by node and merges the items in
  request order; `_refresh` and `_delete_by_query` run on every data node (counts summed); `_search`, `_count`,
  `_msearch` and `_cat/count` send the shard phase to each node holding a searched shard and reduce the partial
  results on the coordinating node, exactly as one node reduces its own shards (top hits by the sort keys, every
  aggregation merged from its partial state). A forwarded request carries the sender's state version, and the
  receiver waits until it has applied that version.
- **Health and cat APIs.** `_cluster/health` and `_cat/health` count the live nodes and data nodes and the shards
  of the cluster state: red while a primary is unassigned, yellow while an index asks for replicas, green otherwise.
  `_cat/nodes` and `_nodes` list the live members (the manager marked); `_cat/shards` and `_cat/indices` show each
  primary on its node with the documents and size that node reports. `GET /` shows the cluster's uuid.
- **Not in a cluster yet.** Rollups and ISM do not run, and their APIs answer 400; `_mget` answers 400 (a document's
  `GET` works); `index_definitions_dir` is refused at startup. A node whose `data_dir` holds indices but no cluster
  files refuses to start in a cluster, so single-node data is never dropped. Searches with `collapse` or `top_hits`
  need all their shards on one node and answer 400 otherwise.

## Consequences

- A three-node cluster survives the loss of one node: a new manager is elected within about two seconds and keeps
  the metadata. Shards on a lost data node are unassigned and the cluster is red until the node returns with its
  data; searches report those shards in `_shards.failed`, writes routed to them answer 503
  (`unavailable_shards_exception`). No acknowledged write is lost when the node returns.
- **Documented divergences:** no replicas (an index that asks for them is yellow); no transport TLS (run the
  transport on a private network); a member cannot be removed, nor voting exclusions set, through the API; `_stats` and
  `_nodes/stats` report the answering node's shards only; rollover conditions measure the
  manager's own shards; `dfs_query_then_fetch` sums term statistics per node; a single node's data cannot be moved
  into a cluster.
- The single-node path is unchanged: without seed hosts or initial cluster managers nothing of this runs.
- Replicas (C5) can reuse the allocation and the forwarding: a replica is one more allocated copy, written after its
  primary.
