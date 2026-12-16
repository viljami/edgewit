# 0015. Rollover creates the new index and moves the write alias in one catalog commit

Status: accepted (#150, T-150). Spec §4 (Rollover), §5.

## Context

Ruuvi Home Lite keeps one index per month and creates each month's index itself (findings rows 1 and 2). With
aliases (ADR 0014) and templates (T-149), OpenSearch's answer is a write alias rolled over to a new index when the
current one is old or big enough, by hand (`POST /{alias}/_rollover`) or by an ISM policy (#151). The 3.10.1 oracle is
the reference (`compat/rollover.rs`).

## Decision

- **One commit.** The new index is built like `PUT /{index}` builds one (the matching template under the request's
  `settings`, `mappings` and `aliases`), then created and made the write index in one `Catalog::transact`: the
  catalog never shows the new index without the alias, or the alias without a write index. Its shard opens on first
  use, as every index's does.
- **The alias moves as in OpenSearch:** an old write index with `is_write_index: true` keeps the alias with `false`
  and the new index gets `true`; an alias whose only index had no flag leaves the old index for the new one.
- **Names:** `/{alias}/_rollover/{new_index}` names the new index; otherwise the old name's trailing number plus one,
  zero-padded to six digits, and OpenSearch's error when the old name has no `-<digits>` ending.
- **Conditions:** `max_age` (since the old index's `creation_date`), `max_docs` (searchable documents, as OpenSearch
  counts them after a refresh) and `max_size`/`max_primary_shard_size` (the index directory's size on disk; one
  shard, so they are the same). Without conditions the rollover happens; with them, when any is met. Each result is
  reported under OpenSearch's `[name: value]` key. `dry_run` checks without changing anything.

## Divergences

- Sizes are the bytes on disk of the WAL and the tantivy segments, not Lucene's store size, so a size condition
  trips at a different document count than on OpenSearch.
- Data streams are not supported (spec §1); a rollover target must be an alias.

## Consequences

ISM's `rollover` action (#151) calls the same function with the policy's conditions.
