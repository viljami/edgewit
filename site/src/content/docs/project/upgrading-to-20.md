---
title: Upgrading to 20.0
description: Edgewit 20.0 refuses the queries, templates and mappings that OpenSearch refuses, with the same errors.
---

Edgewit 20.0 refuses requests with a mistake that it used to overlook, as OpenSearch 3.10.1 does. Nothing changes on disk, and no index needs a reindex. A client that also works with OpenSearch needs no change.

## Queries that are now a 400

| Query | 19.x | 20.0 |
|---|---|---|
| `geo_distance` or `geo_bounding_box` on a field that the index does not have | no hits | `failed to find geo field [place]`; with `"ignore_unmapped": true` still no hits |
| `geo_distance` with a `distance` of 0 or less | no hits | `distance must be greater than zero` |
| `term` with a list | searched for the text `["a","b"]` | `[term] query does not support array of values`; use `terms` |
| `terms` with `null` or a list among its values | left `null` out, searched for the text of the list | `No value specified for terms query`, or `unknown token` |
| `match`, `prefix`, `wildcard`, `regexp`, `fuzzy` and their relatives with a list or an object as the value | searched for its text | names the parameter or the place |
| `ids` with `null`, a list or an object among its values | searched for its text | `failed to parse field [values]` |
| `query_string` with both `fields` and `default_field` | used `fields` | `cannot use [fields] parameter in conjunction with [default_field]` |
| `lenient` or `ignore_unmapped` with another value than `true` or `false`, such as `"TRUE"` | took it as `false` | `Failed to parse value [TRUE] as only [true] or [false] are allowed.` |
| `validation_method`, `distance_type`, `type`, `cutoff_frequency` or `max_determinized_states` with a value that they do not have | ignored it | names the value |
| `now+99999999999d` in a `range` | a date far away | `For input string: "99999999999"` |

`"validation_method": "COERCE"` now brings a place that is out of range into range. Before, such a query was refused.

## Templates that are now a 400

- **Names and patterns** with a space, a comma, `#`, `*` or `_` at the start, such as `PUT /_index_template/a,b`. Stored templates keep working, whatever their name.
- **`_meta`** that is no object, and `composed_of` that is no list.
- **A filter of an alias** that is no query, in an index template or in a component template that it uses.

A legacy template (`/_template`) with a bad filter is stored now, as in OpenSearch, and the index that it would give the alias is refused.

## Texts of errors

Scripts that look for the text of an error may need the new one: a template lists everything that is wrong with it, a mapping starts with `Failed to parse mapping [_doc]:`, and more of them have the type `invalid_index_template_exception` or `mapper_parsing_exception`.

## What to do

- **Searches:** give `"ignore_unmapped": true` to geo queries that run over indices without the field, such as a pattern `logs-*` or a map in a dashboard.
- **Stored queries:** look for the queries of the first table in the filters of aliases (`GET /_alias`), in roles (`dls`), in alerting monitors and in `percolator` fields, and save them corrected before the upgrade. Afterwards an alias with such a filter finds nothing, and a search by a user with such a role or over such a `percolator` field is a 400.
