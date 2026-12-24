# 0232. The fields searched by default, and three more index settings

Status: accepted. Spec §4 (settings, search).

## Context

Four index settings of OpenSearch were an "unknown setting", so an index template that has one could not be stored:
`index.query.default_field`, `index.highlight.max_analyzed_offset`, `index.max_script_fields` and `index.max_refresh_listeners`. Filebeat's
template sets the first. `GET /_settings`, `GET /_mappings` and `POST /{index}/_mapping` were a 400 or a 405.

## Decision

- **`index.query.default_field`** is a field, a list of them, or a text with commas; each may have a boost and `*`. `query_string`,
  `simple_query_string`, `multi_match` and `q=` search these fields when they name none, on each index by its own setting. A list with `*` in it is
  every field, which is the default. The query gets the fields where the names of aliases are replaced, before it is compiled, so counting,
  highlighting, `_validate` and `_explain` see them too.
- **`index.highlight.max_analyzed_offset`** refuses to mark a value that is longer, all values of a field counted together, unless the index has
  the places of its words (`index_options: offsets`, or a `term_vector` with offsets) or the search says how far to look:
- **`max_analyzer_offset`** in `highlight` marks only words that start this far into a value or before. It was refused before.
- **`index.max_script_fields`** and **`index.max_refresh_listeners`** are checked, kept and shown. There are no `script_fields`, and any number of
  requests may wait for a refresh.
- **Other names:** `/{index}/_mappings` and `/_mappings` are `_mapping`, a `POST` to it is a `PUT`, and `/_settings` is `/_all/_settings`. The path is
  rewritten before permissions and the cluster read it, so there is one rule for both names.

The settings are stored with those of ADR 0104, in the same map, so the format on disk stays.

## Checked

Fifteen compat tests on OpenSearch 3.10.1 and on Edgewit, and 1,542 requests sent to both.

## Consequences

- **Documented divergences:**
  - Without the setting, Edgewit marks values of any length. OpenSearch refuses those past 1,000,000 characters.
  - The limits hold when the query has a word to look for in the field. OpenSearch also refuses under a query without words, such as `match_all`.
  - Highlighting is that of `unified`. With `type: plain`, OpenSearch cuts the value at `max_analyzer_offset`.
  - A boost that is no number (`title^x`) is a 400 when a query uses it, as in OpenSearch; in an aggregation OpenSearch names another error.
  - Errors about a request by another name show the first name: `/_all/_settings` for `/_settings`.
