# 0320. Asynchronous search: OpenSearch's `_plugins/_asynchronous_search`

Status: accepted. Spec §4.

## Context

A search over a year of data takes longer than a proxy, a browser or a phone keeps a connection open. Edgewit stops a search whose client leaves (ADR 0115), so such a search never ended. OpenSearch has the [asynchronous search plugin](https://docs.opensearch.org/3.10/search-plugins/async/index/) for this: a request starts the search and answers with an id, and the result is read later.

How OpenSearch 3.10.1 answers was recorded with about 120 requests, and its plugin was read where an answer does not show the reason.

## Decision

- **The endpoints and answers of the plugin.** `POST [/{index}]/_plugins/_asynchronous_search` takes a search with the parameters of `_search`, and `wait_for_completion_timeout` (1 s), `keep_on_completion` (false) and `keep_alive` (1 day, at least a minute). `GET` and `DELETE …/{id}` read and delete it. `…/stats` and `…/_nodes/{node_id}/stats` count.
- **The search is that of `_search`.** Both make a `Prepared` search and run it. What is wrong with the request is refused before that with a 400, and what goes wrong in the search is the `error` of an answer with status 200, as in the plugin.
- **It runs in a task of its own,** which the request waits for. The task carries the audit scope and the `X-Opaque-Id` of the request. Deleting the search, `max_search_running_time` and the end of `keep_alive` drop the task, which stops the search on every node (ADR 0115). A client that leaves before it has an answer does the same: nobody else knows the id.
- **A kept result is a file,** `<data_dir>/async_searches/<id>`, written like every other file of the data directory: replaced at once, and encrypted with the disk key. It survives a restart. In memory are only its times and its owner. What expired is deleted every minute, and is not readable before that either.
- **The states** are `RUNNING`, `PERSISTING` (done, with a result that goes to disk), `STORE_RESIDENT` (read from disk) and `CLOSED` (done, and gone after this answer). An error is kept only with `persist_search_failures`.
- **An id names its node,** as those of scrolls do (ADR 0094). In a cluster the node that the client asks runs the search, and any node passes a request for its id on to it.
- **The five settings that can be changed while the plugin runs** are there with its defaults: `plugins.asynchronous_search.max_keep_alive` (5d), `max_search_running_time` (12h), `max_wait_for_completion_timeout` (1m), `node_concurrent_running_searches` (20) and `persist_search_failures` (false).
- **Permissions are the plugin's.** A submit needs `cluster:admin/opendistro/asynchronous_search/submit` and `indices:data/read/search` on the indices; a point in time needs it on its indices. Reading and deleting need `…/get` and `…/delete`, and the user has to have every backend role of the one who sent the search. Anyone else gets the 404 of a search that does not exist. Document- and field-level security apply when the search runs, with the roles of its owner.
- **The audit log records the documents once, when the search finds them,** and not when the result is read, as OpenSearch does.

## Documented divergences

- A running search shows no hits and 0 successful shards. OpenSearch shows the shards that are done and, after a while, partly reduced aggregations.
- The search is not in `_tasks`. `DELETE` stops it.
- A result is on one node and goes with it. OpenSearch keeps results in the index `.opendistro-asynchronous-search-response`, which can have replicas.
- A `search_pipeline` in the URL is applied, and one that does not exist is a 400. The plugin ignores the parameter, though it applies `index.search.default_pipeline`.
- The old paths under `_opendistro` are not there, and neither are the plugin's settings that only a restart changes.
- When a point in time is on another node of a cluster, and the client does not wait for the end of the search, the audit log has no entry for the documents.

## Consequences

`_plugins/_asynchronous_search` cannot be the path of a sidecar plugin (ADR 0051) any more.
