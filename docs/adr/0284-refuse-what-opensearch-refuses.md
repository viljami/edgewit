# 0284. Refuse the templates, mappings and queries that OpenSearch refuses

Status: accepted. Spec §4. Extends ADR 0035, 0200, 0250 and 0283.

## Context

ADR 0283 gave refused queries OpenSearch's texts and left the queries that only Edgewit answers for a major version. Index templates, component templates and legacy templates had OpenSearch's status, but 114 of 215 refused bodies differed in the type or the text. Edgewit also stored templates with names that OpenSearch refuses, such as `a,b`.

## Decision

- **Bodies are read by one reader.** `object_shape` holds what an object may have, as OpenSearch's `ConstructingObjectParser` does, and gives its errors with their places. Rated searches had it for themselves; templates now use it too.
- **A template tells everything that is wrong with it.** Names, patterns and settings are checked together and listed as `Validation Failed: 1: …;2: …;`. An index with several wrong settings names the first, and the others as `suppressed`.
- **What an index template composes is checked when it is stored,** also the filters of its aliases. A component template keeps a bad filter until an index template takes it in, as in OpenSearch.
- **Queries: a value of the wrong kind is refused, not read as something else.** This holds for lists, objects and `null` where one value is expected, for flags, for the options of `geo_distance` and `geo_bounding_box`, and for a place field that the index does not have (unless `ignore_unmapped` is `true`).
- **Places out of range follow `validation_method`:** `STRICT` refuses them on the shard and lists each, `COERCE` brings them into range, `IGNORE_MALFORMED` fails with Lucene's words.
- **A stored query that is now refused closes its door.** An alias whose filter no longer parses matches no document. Before, such an alias showed all of them. A role with such a query refuses the search, and so does a percolator field.
- **One major version for all of it.** The names of templates, the queries and the texts change once, with one upgrade page.

## How it was compared

Both servers got the same bodies: 393 templates, settings and mappings, and 209 queries beside the 520 of ADR 0283. The refusals that are the same to the letter are in two lists, `template/tests/refused.json` (344) and `search/tests/refused.json` (577). Edgewit's own tests and the compat tests (`refused_definitions.rs`, `refused_queries.rs`) read both. 1,320 queries for boxes and circles with places in and out of range find the same points on both.

## Consequences

What still differs:

| Refused | OpenSearch | Edgewit |
|---|---|---|
| a setting that Edgewit does not have, such as `index.gc_deletes` | names the bad value | `unknown setting` |
| a section of a legacy template that is no object | 500 `class_cast_exception` | 400 |
| an alias in an index template that is no object | a text that names the wrong key | `failed to parse alias [a]` |
| `dynamic: null`, a number in `dynamic_templates` or `_meta` | the text of a Java exception | what is wrong |
| two unknown keys in a mapping | in the order given | in the order of the alphabet |
| a composable template with `"version": -1` | never answers | 400 |
| a `boost` below 0 in `fields` | shows the query as JSON | names the query |
| a number where a flag is expected | the words of its JSON parser | `Failed to parse value [3] as only [true] or [false] are allowed.` |

Refused by Edgewit alone: a date `format` that it cannot read (ADR 0254), and `{"span_term": {"field": {"value": …}}}` with a list. Answered by Edgewit alone: `{"term": {"field": {"value": {…}}}}` with an object, which finds nothing.
