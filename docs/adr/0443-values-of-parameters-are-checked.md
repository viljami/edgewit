# 0443: values of URL parameters are checked, also where they change nothing

- Date: 2026-12-28
- Changes: [ADR 0002](0002-errors-and-parameters.md), [ADR 0024](0024-balance-and-replica-reads.md)

## Context

The 4,580 requests of [ADR 0419](0419-parameters-of-every-request.md) also showed the other side: on 68 endpoints Edgewit took a value that OpenSearch refuses, such as
`timeout=zz`, `slices=0` or `df=title` without a `q`. Most of those parameters change nothing in Edgewit, so nobody had read them. A client with a typo learned of it only
on OpenSearch.

`GET /_cluster/health` was worse: `wait_for_nodes`, `wait_for_active_shards` and `wait_for_no_initializing_shards` were known and passed over. A script that waited for three
nodes went on with one.

## Decision

- **One table names the routes, the parameters and what each value has to be** (`params/checked.rs`). A layer in front of the router reads it, as OpenSearch reads a
  request's parameters before it looks at the cluster. A parameter that a route uses itself is still checked there.
- **`_cluster/health` waits for all that it is asked to wait for**, and answers 408 with `timed_out` when `timeout` comes first. `wait_for_nodes` takes `3`, `>=3`, `<=3`,
  `>3`, `<3` and `ge(3)`, `le(3)`, `gt(3)`, `lt(3)`.
- **A parameter that nothing reads is unknown**: `df`, `analyzer`, `default_operator`, `analyze_wildcard` and `lenient` without `q`, `q` beside a body in `_count`,
  `task_execution_timeout` without `wait_for_completion=false`, `timeout` and `cluster_manager_timeout` where OpenSearch has none, and whatever chooses rows in a request for
  the `help` of a `_cat` table.
- **`wait_for_active_shards` is `all` or a number.** `ALL` and `index-setting` were taken; without the parameter the setting of the index counts, as before.
- **A new major version**, because a request that worked can be a 400.

## Differences that stay

- `flat_settings=x` in `_cluster/state` is a 400 also when the answer has no settings.
- `<` and `>` in a URL have to be written as `%3C` and `%3E`: the HTTP library refuses them raw, where OpenSearch takes them. `ge(3)` needs no care.
- `wait_for_nodes=ge(` is a 400, where OpenSearch fails with a 500.
- `GET /_data_stream/{alias}` with the alias of an ordinary index answers with an empty list, where OpenSearch has a 400.
