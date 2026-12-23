# 0159. Aliases of data streams

Status: accepted. Spec §4 (Data streams, Aliases). Builds on ADR 0014 (aliases) and ADR 0130 (data streams).

## Context

An application reads `logs`, an alias of an index. To move its data to a data stream, the alias has to follow, and
OpenSearch 3.10.1 refuses that: `POST /_aliases` answers "no such index" for a stream. A template can give each backing
index an alias, but nothing can change or remove it later (OpenSearch issue 2015). Elasticsearch has such aliases.

## Decision

- **The alias belongs to the stream.** `add` and `remove` take a stream's name, and `GET /_alias`, `_cat/aliases` and
  `_resolve/index` show the alias under the stream, as Elasticsearch does. A stream is still what its backing indices say
  (ADR 0130): each of them holds the stream's aliases, in one catalog commit, and a rollover hands them to the next one.
- **To every read, it is an alias of the backing indices.** Filters, wildcards and permissions work without new code.
- **Writes need `is_write_index: true`**, as in Elasticsearch, and go to the newest backing index. They take new documents
  only, like writes to the stream.
- **An alias may name indices and streams together.** Elasticsearch refuses that. With it, `logs` covers the old index until
  its data has aged out, while the stream takes the writes.
- **A wildcard takes indices first.** `add` with `logs-*` means the indices it matches, as in OpenSearch, and streams only
  when it matches none. `remove` with a wildcard takes the alias from both.
- **The aliases of a template stay as OpenSearch has them:** each backing index gets those the template has when it is
  created, and shows them itself. `remove` with the stream's name takes them from the present backing indices. The next
  one gets them again unless the template changes too.
- **Snapshots** hold the aliases with the stream. A restore gives them back once all backing indices are there, since
  each of them alone would claim the writes.
- **In a cluster every node must know them**, because an older manager would leave them out of the next backing index.

## Consequences

- **Divergences:** three requests that OpenSearch answers with a 404 now work: `add` and `remove` on a stream, and
  `GET /{stream}/_alias` for a stream that has an alias of its own. A stream without one is still that 404. Two lines of a
  compatibility test that recorded the 404 of `add` are gone.
- An alias of a stream has no routing, and a stream cannot be the target of `remove_index`.
- One document cannot be read by id through such an alias, as through the stream.
