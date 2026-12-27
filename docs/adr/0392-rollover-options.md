# 0392: What makes an index roll over

- Date: 2026-12-27

## Context

A policy could say "a day or 1 GB, whichever comes first", but not "a day, and at least a thousand documents". A quiet
data stream therefore got an empty index a day. OpenSearch 3.10.1 has `any_of` and `prevent_empty_rollover` for this,
which Edgewit refused. It kept `copy_alias` and did nothing with it, and did not know the index setting `rollover_skip`.
`min_primary_shard_size`, and `max_primary_shard_size` of `_rollover`, looked at the size of the whole index: with four
shards an index rolled over at a quarter of the size.

## Decision

- **The action judges its conditions itself** and then asks for a rollover without any. `_rollover` has no groups in
  OpenSearch, and gets none here.
- Within a group of `any_of` every condition must hold, and one group is enough. Conditions beside the groups are refused.
- `prevent_empty_rollover` looks at the documents first, as in OpenSearch: the other conditions do not count until there
  is one.
- `copy_alias` copies the aliases after the rollover, with their filters and routing. Which index an alias writes to is
  left as the rollover settled it. When copying fails, the action is tried again and does not roll over twice.
- The size of a shard is that of the largest primary. `explain` names it, and shows times and sizes as OpenSearch does
  (`1.5h`, `7.6kb`), with the messages of 3.10.1.

## Consequences

- In a cluster a policy with `any_of` or `prevent_empty_rollover` needs every node to run 24.1: an older one would find
  no condition and roll over at once.
- An index of several shards under `min_primary_shard_size` now grows to the size that the policy says.
- `rollover_skip` completes the action without a new index. A `min_rollover_age` after it is never met, as in OpenSearch.
