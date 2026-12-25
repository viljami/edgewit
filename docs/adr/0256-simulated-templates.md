# 0256. What a template would give

Status: accepted. Spec §4. Amends ADR 0200.

## Decision

- `POST /_index_template/_simulate_index/{index}` and `POST /_index_template/_simulate[/{name}]` compose the templates with the code that makes an index (`template::simulate`), and store nothing. A template in the body has
  to pass the checks of `PUT`, and competes with the stored ones, or stands in the place of `{name}`.
- Any node of a cluster answers, from its own copy of the templates.
- `{index}` in the name of an alias of a composable template is the name of the index. Until now only legacy templates did this, and an index got an alias called `{index}`.

## Where Edgewit differs

- `overlapping` lists the composable templates by name and then the legacy ones; the order in OpenSearch is that of a hash table.
- `{index}` is `simulate_template_index` when no index is named; OpenSearch adds a random end.
- `index_patterns: []` is a 400, as in `PUT`.
