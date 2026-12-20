# 0067. Global state in snapshots

Status: accepted. Spec §5 (snapshots). Builds on ADR 0025, ADR 0064 and ADR 0066.
Fourth part of milestone C10 ("snapshots v2") of the clustering plan.

## Context

A snapshot recorded `include_global_state` but kept none: templates, component templates, ingest pipelines and
persistent cluster settings were lost with the cluster. OpenSearch keeps them in a snapshot by default and puts them
back on a restore that asks for them, which is how a cluster is rebuilt from backup.

## Decision

- **The global state is the files that hold it.** `cluster_settings.json` (persistent settings only),
  `templates.json`, `component_templates.json` and `ingest_pipelines.json` under `data_dir`. With
  `include_global_state` (default `true`) the step that starts a snapshot copies each one that exists into
  `<snapshot>/global/`. Only these names are read or written, and only as plain file names.
- **`_restore` with `include_global_state: true`** (default `false`, as in OpenSearch) writes back each file the
  snapshot holds, before the indices, and reloads the templates, pipelines and settings. A file replaces the
  current one whole, as OpenSearch replaces each kind of global metadata a snapshot holds (persistent settings,
  composable and component templates, pipelines). A kind the snapshot does not hold stays as it is, so restoring
  the global state of a snapshot taken without it changes nothing.
- **In a cluster** the restoring node sends the files to the cluster manager on a new transport endpoint
  (`/_cluster_internal/global_state`). The manager writes them under its metadata lock, publishes them like any
  metadata change, and answers once every node has applied them. The restore itself still runs on the node asked,
  so a long restore keeps no request to the manager open.
- ISM policies and rollup jobs are left out: OpenSearch keeps them in system indices, not the global state.

## Consequences

- A cluster can be rebuilt from a snapshot: settings, templates and pipelines first, then the indices.
- Snapshots taken before 3.27.0 hold no global state; restoring theirs changes nothing.
