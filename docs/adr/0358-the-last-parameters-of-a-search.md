# 0358. The last parameters of a search

Status: accepted. Spec §4, §5. Amends ADR 0115 and ADR 0221.

## Context

The URL of `_search` refused `cancel_after_time_interval`, `phase_took` and `suggest_field` with its three companions. The header of
a search in a `_msearch` took the first two and passed over them.

## Decision

- **A search with a `cancel_after_time_interval` is dropped when the time is over.** Dropping stops it on every node, as when its
  client leaves (ADR 0115). The answer is a 500 that names the limit, where a `timeout` answers with what was found.
  `search.cancel_after_time_interval` is the limit of searches that give none; `-1` lifts it for one search.
- **`phase_took` tells one time.** A shard finds and shows its hits in one step, so `query` has all of it and the other five phases are 0. OpenSearch
  does the same when a search reads one shard. `search.phase_took_enabled` shows it in every answer.
- **`suggest_field` becomes a `term` suggester in the body,** named like the field, in place of the body's own `suggest`.

## Checked

19 requests on OpenSearch 3.10.1 and on Edgewit by the compat tests. The limit is tested on one node and on three, for `_search` and
`_msearch`, from the request and from the setting.

## Consequences

- Divergences: `suggest_mode` may be left out and is `missing` then (OpenSearch: a 500). The error of a cancelled search
  names one shard, without its node. In a search over several shards, OpenSearch splits its time between `query` and `fetch`.
- The next pages of a scroll have no limit and show no phases.
- `verbose_pipeline` stays refused.
