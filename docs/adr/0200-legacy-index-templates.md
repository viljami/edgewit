# 0200. Legacy index templates (`_template`)

Status: accepted. Spec §4 (index templates).

## Context

OpenSearch has two kinds of index templates. Composable ones (`_index_template`) came with Elasticsearch 7.8; older shippers and
scripts still write the first kind with `PUT /_template/{name}`. Edgewit answered that with a 404, and `GET /_template` with `{}`.

## Decision

- **Two stores, one shape.** Legacy templates are kept in `legacy_templates.json`, next to `templates.json`, and replaced the same
  way. One is an order, a version and the parts of a composable template, so parsing settings, mappings and aliases, matching names
  and merging with a create body are shared code.
- **A composable template wins outright.** When one matches a new index, no legacy template is read, as in OpenSearch.
- **Else every legacy template that matches applies**, the higher `order` over the lower, and the create body over all of them.
  Mappings merge key by key, down into each field. Lists of dynamic templates merge by name, those of the higher `order` first.
- **They go where the other templates go**: the cluster's metadata, the snapshot's global state, `_cluster/state` and
  `_cat/templates`, and the cluster permissions `indices:admin/template/{put,get,delete}`.
- **A mapping error names its cause.** `caused_by` is now there for every wrapped mapping error, wherever the mapping came from,
  because OpenSearch's answer for a refused template has it.

## Checked

28 compat tests recorded on OpenSearch 3.10.1: the five methods, every form of the body, 22 refused bodies with their whole error,
and which templates an index gets.

## Consequences

- In a cluster, upgrade every node before storing one: an older manager does not know the file.
- **Documented divergences:**
  - 400 where OpenSearch answers 500: a section of the wrong type, an `order` beyond 32 bits, `null` as a pattern, and an alias
    named like the new index.
  - A parameter of an alias that nobody knows, and an alias filter that is not a query, are refused when the template is stored.
    OpenSearch stores them; it ignores the first, and the second fails each index that the template makes.
  - Text after the end of the JSON is refused.
  - When several settings are wrong, only the first is named: there is no `suppressed` list.
  - Among templates with the same `order`, the first by name wins over the others. OpenSearch leaves this undefined.
  - `_source` in mappings is refused, as in every mapping.
