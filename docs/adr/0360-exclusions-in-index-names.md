# 0360. Exclusions in the names of a request

Status: accepted. Spec §4 (index paths). Amends ADR 0207.

## Context

In OpenSearch `logs-*,-logs-old` names every `logs-*` index but `logs-old`. Edgewit read `-logs-old` as a name. That gave a 404 for a name, and
for a wildcard it gave nothing at all: `DELETE /logs-*,-logs-keep*` deleted the `logs-keep*` indices, and a search over
`logs-*,-logs-test*` read them. The gaps page said that such a request could only be refused.

## Decision

- **`-` excludes only after a wildcard**, as in OpenSearch. Before one it belongs to the name, and no index can have such a name.
- **An exclusion takes out what the parts before it reach.** A part after it can add an index again.
- **It takes out names, as OpenSearch does.** `logs-*,-current` leaves the indices of the alias `current` in, and `current,logs-*,-logs-1`
  still reaches `logs-1` through the alias, with the filter and the routing of the alias.
- **An excluded name must be there**, unless `ignore_unavailable=true`. With `allow_no_indices=false` an excluded wildcard must match something, and
  something must be left.
- **One function reads the parts** (`catalog::parts`). Everything that split an expression at its commas uses it: the indices, the
  filters and routing of aliases, data streams, `_resolve/index`, alias actions, snapshots, monitors, detectors and the permission check.
- **An exclusion needs no permission.** A wildcard needs one on the indices that are left, so a user of `logs-a` may ask for `*,-secret`
  where `secret` is the only other index.
- **Names of aliases** (`_alias/{names}`, `_cat/aliases/{names}`, and the aliases that an action removes) have a rule of their own: `-` always
  excludes, and `new,-new` is a 404 for both.
- **A clone and a restore** take exclusions out last, wherever they stand; a list of nothing but exclusions starts from every index.

Three differences on the same path are fixed with it. `HEAD /_alias/logs-*` is a 200 when no alias matches, as a wildcard misses no name. The
wildcards of an alias action and of `_search_shards` pass over closed indices.

## Checked

31 compat tests, recorded from OpenSearch 3.10.1, send 24 lists of names to 14 endpoints that read, 11 lists of alias names to 4 endpoints, and
13 changes whose effect on five indices and a data stream is read back. Clones, restores and permissions have tests of Edgewit's own.

## Consequences

- A request with an excluded wildcard now reaches fewer indices than before, and one with an excluded name works where it was a 404. No setting
  brings the old reading back.
- An excluded name that is not there is a 404, so a user can learn that an index exists that the user may not read. OpenSearch tells as much.
- Divergences: `DELETE /_data_stream/logs-*,-logs-a` keeps `logs-a`, which OpenSearch 3.10.1 deletes. `GET /_data_stream` takes an excluded alias
  where OpenSearch refuses it, as it did for a named one. `_resolve/index` leaves out an index that is named, matched and excluded, where OpenSearch
  shows it, because its list holds the name twice.
