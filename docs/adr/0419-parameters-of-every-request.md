# 0419: the URL parameters of OpenSearch's own list

- Date: 2026-12-28
- Changes: [ADR 0002](0002-errors-and-parameters.md)
- See also: [ADR 0443](0443-values-of-parameters-are-checked.md), for the values that OpenSearch refuses

## Context

OpenSearch publishes a list of its endpoints and of the parameters each takes (`rest-api-spec`). We sent both servers each parameter of that list, once with a
value that fits and once with one that does not: 4,580 requests. 757 had another status. Most of them were parameters that Edgewit refused and OpenSearch takes:
`human` on 112 endpoints, `timeout` on 21, and most of what shapes a `_cat` table.

## Decision

- **`human` is read in one place for every route.** Where an answer has sizes and times, each number gets its readable form beside it, by OpenSearch's rule for the
  name: `size_in_bytes` and `size`, `total_time_in_millis` and `total_time`. The rule was checked against 69,454 numbers in OpenSearch's answers. The settings of
  an index get `creation_date_string` and `version.created_string`.
- **`format=yaml` and `Accept: application/yaml` answer in YAML** on every route but those of the plugins, which have formats of their own. An unknown `format` is
  JSON, or text in `_cat`, as in OpenSearch.
- **`_cat` takes `limit` and `ts`**, and the parameters that have nothing to do in a table (`bytes`, `pri`, `size`, `time`, `timeout`). A name in `h` that no
  column has is left out. `_cat/indices` takes `health`.
- **`PUT /{index}/_settings` takes `preserve_existing`**, which keeps what the index has already, and **`PUT /{index}/_mapping` takes `write_index_only`**, which
  changes only the index that writes to an alias go to. Both take `timeout`.
- **`GET /{index}` takes `flat_settings` and `include_defaults`.**
- **`_delete_by_query` and `_update_by_query` take `q`** and what shapes it, `size` (the old name of `max_docs`), `ignore_unavailable` and `allow_no_indices`. The
  parameters of a search that shape only its answer (`_source`, `version`, `stats`, `search_type`) change nothing, and `from` and
  `request_cache=true` are refused, as in OpenSearch.

## Differences that stay

- `format=cbor` and `format=smile` are a 400 that names Edgewit's formats. A body in YAML is not read.
- YAML has the fields in the order of the alphabet, as Edgewit's JSON has. Texts stay on one line, where OpenSearch breaks them after 80 signs, and names with
  signs of YAML's own are in double quotes, where OpenSearch uses single ones. Both read as the same values.
- `sort`, `terminate_after` and `search_timeout` of a request by query are refused: they would choose other documents.
- `system` in `_cat/indices`, `detailed` in `_cat/segment_replication` and `type` other than `cpu` in `_nodes/hot_threads` are refused.
- `POST /{index}/_open` answers once the index is open; `wait_for_completion=false` is refused.
- `size` changes no figure of a `_cat` table.
