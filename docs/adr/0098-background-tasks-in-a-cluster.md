# 0098. Background tasks in a cluster

Status: accepted. Spec §3 (tasks). Milestone C15 of the clustering plan ("admin without refusals"), part 2. Lifts the
refusal of `wait_for_completion=false` in a cluster (ADR 0041).

## Context

In a cluster, `_delete_by_query`, `_update_by_query` and `_reindex` run on every data node, each on its own primaries
(ADR 0025). Each node kept and listed only its own tasks (ADR 0041), so a request with `wait_for_completion=false`
would have answered one node's task id while the others ran unseen: Edgewit refused it with a 400. OpenSearch runs
such a request as a parent task on the coordinating node with child tasks (one per slice or shard request) that name
it in `parent_task_id`; `GET /_tasks` lists every node, `group_by=parents` puts children under their parent, and
cancelling the parent cancels the children.

## Decision

- **A parent task on the coordinating node.** With `wait_for_completion=false` the coordinating node starts a task
  for the request's action, sends its own part first, and answers `{"task": "<node>:<id>"}` of the parent once that
  part has started. A request its own node refuses (a bad query, an unknown parameter) is refused at once, as in
  OpenSearch; an error found while running, such as a missing index, is kept as the task's `error`.
- **One child task per data node.** Every data node runs its part as a task whose `parent_task_id` is the parent, sent
  with an internal header that only the cluster transport sets (a client's is removed). The parent takes its
  `description` from its part here.
- **The parent's result** is every part's response added up (`total`, `updated`, `created`, `deleted`, `batches`,
  `failures` …, `took` the longest), or the first error. `GET /_tasks/{id}` on the coordinating node shows it.
- **The tasks API spans the cluster.** `GET /_tasks` and `POST /_tasks/_cancel` run on every live node and merge
  their `nodes`; `group_by=parents` puts each child under its parent, whatever node runs it; `nodes=_local` is this
  node. `GET /_tasks/{id}` and `POST /_tasks/{id}/_cancel` run on the node the id names, from any node.
  `parent_task_id` selects a parent's children, as in OpenSearch.
- **Cancelling the parent** cancels its children on every node, before their next batch; the merged response then
  says `"canceled": "by user request"`.

## Consequences

- A long `_reindex` or by-query in a cluster can be started, followed from any node and cancelled, as in OpenSearch.
- **Documented divergences.** Results stay in memory on the coordinating node (ADR 0041): if that node restarts, the
  parent is forgotten while the parts finish. A running parent shows no counters of its own (its children do), and
  a part on a node that leaves is reported as that node's error. A node that does not answer a list is left out,
  without OpenSearch's `node_failures`.
