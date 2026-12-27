---
title: Upgrading to 21.0
description: Edgewit 21.0 takes value_type in every aggregation, quote_field_suffix in searches, and names mistakes in _source and _mget.
---

Edgewit 21.0 gives effect to parameters that it used to pass over, and refuses names that do not exist, as OpenSearch 3.10.1 does. Nothing changes on disk, and no index needs a reindex. A client that also works with OpenSearch needs no change.

## What answers differently

| Request | 20.x | 21.0 |
|---|---|---|
| `terms` on a number with `"value_type": "string"` | keys are numbers, in their order | keys are texts, `"10"` before `"5"` |
| `terms` with `long`, `double`, `date` or `boolean` on a `keyword` or `ip` | ignored the type | `Expected numeric type on field [page], but got [keyword]` |
| `terms` or `weighted_avg` with an unknown type | ignored it | `Unknown value type [text]` |
| `weighted_avg` with `string` or `ip` | ignored it | a 400 that names the type |
| `extended_stats` of a single value | `variance_sampling` and `std_deviation_sampling` are `0.0` | `"NaN"`, as text |
| `sum`, `avg` and `stats` above the greatest double | `null` | `"Infinity"`, as text |
| `multi_terms` on a `boolean` | the key holds `"true"` | the key holds `true`; `key_as_string` stays as it was |
| `query_string` or `simple_query_string` with `quote_field_suffix` | ignored it | searches phrases in the fields with that ending |
| `_source` with a name other than `includes` and `excludes`, or `null` | showed the whole document | `Unknown key for a START_ARRAY in [fields].`, for one |
| `_mget` with something other than lists of `docs` and `ids` | ignored it | `unknown key [size]` or `unexpected token` |

## What to do

- **Requests:** look for `value_type` in saved searches, dashboards and monitors. Leave it out where the index has the field.
- **`_source`:** a search that is now refused has shown more fields than it asked for. Correct the name.
- **Clients:** where a program reads `variance_sampling`, `std_deviation_sampling` or their bounds, let it take a text.
