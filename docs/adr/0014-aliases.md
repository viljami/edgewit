# 0014. Aliases live on their indices in the catalog

Status: accepted (#147, T-147). Spec §4 (Aliases), §5.

## Context

Ruuvi Home Lite searches `ruuvi-readings-*` because Edgewit has no aliases (findings row 3), and rollover and ISM
(#150, #151) need a write alias to move from one index to the next. OpenSearch keeps aliases in the cluster state,
on each index's metadata; the 3.10.1 oracle is the reference for every answer (`compat/aliases.rs`).

## Decision

- **An alias is a field of each index it points to** (`IndexMeta.aliases`: name → `filter`, `is_write_index`), so it
  is written with the catalog's atomic commit (ADR 0005) and goes away with its index. Catalogs written before have
  none. `POST /_aliases` applies every action to a copy of the catalog and commits once, so a failing action
  changes nothing, as in OpenSearch.
- **Resolution.** Every multi-target `{index}` resolves an alias name to its indices, and a `*` glob matches alias
  names too. `DELETE /{index}` refuses an alias name with the oracle's "matches an alias" error, and its globs match
  index names only. Writes (`_doc`, `_create`, `_update`, `_bulk`, document deletes) go to the alias's write index:
  the one with `is_write_index: true`, else its only index unless that one says `false`. Single-document reads need
  an alias with one index.
- **Filters** are stored as given and parsed with the search query parser when they are added, so a bad filter is
  refused then ("failed to parse filter for alias [x]"). A search or count gives each index reached only through
  filtered aliases those filters as a non-scoring `filter` clause (several are OR-ed); an index also reached by its
  name, an index glob or an unfiltered alias is not filtered.
- **Checks after every change:** no alias is named like an index (`invalid_alias_name_exception`), no index is named
  like an alias (`invalid_index_name_exception`), and an alias has at most one write index (500
  `illegal_state_exception`, as the oracle answers it).

## Divergences

- `routing`, `index_routing`, `search_routing` and `is_hidden` are refused with 400 "alias setting [x] is not
  supported by Edgewit": one shard has nothing to route, and hidden indices do not exist. OpenSearch's create body
  accepts unknown alias keys silently; Edgewit refuses them (spec §4: rejected, never ignored).
- A malformed `POST /_aliases` action is a 400 `illegal_argument_exception` with the cause's reason, not Jackson's
  positioned `x_content_parse_exception` (ADR 0006).
- `GET /_alias` lists Edgewit's indices only; OpenSearch also lists its system indices.

## Consequences

Rollover and ISM can move a write alias between indices in one catalog commit. `_cat/aliases` and the plural
`/{index}/_aliases/{name}` path are left for later.
