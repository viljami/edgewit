---
title: Upgrading to 23.0
description: Edgewit 23.0 reads the keys of a search body as OpenSearch does, and refuses values that it used to pass over.
---

Edgewit 23.0 reads `size`, `track_total_hits`, `version` and the other keys of a search body as OpenSearch 3.10.1 does. Nothing changes on disk, and no index needs a reindex. A client that also works with OpenSearch needs no change.

## What answers differently

| In the body of a search | 22.x | 23.0 |
|---|---|---|
| `"size": 1.5`, `"from": "x"` | both a 400 | 1.5 is read as 1; `For input string: "x"` |
| `"track_total_hits": "true"` | a 400 | works |
| `"track_total_hits": -2` | counted nothing | a 400; -1 counts nothing |
| `"version": "x"`, also `seq_no_primary_term` and `track_scores` | read as `false` | `Failed to parse value [x] as only [true] or [false] are allowed.` |
| `"version": "true"`, also the same two | read as `false` | read as `true` |
| `"stored_fields": null`, or a number or an object | left out `_source` | a 400 |
| `include_unmapped` in an item of `fields` or `docvalue_fields` | ignored | `[docvalues_field] unknown field [include_unmapped]` |
| `search_after` with no `sort`, or with `_score` descending alone | the second worked | `Sort must contain at least one field.` |
| `"aggs": {}` | an empty `aggregations` | no `aggregations` |

`_mget` reads `_index` and `_id` the same way: a number is a text and a list gives its last value. An empty `_id` is an error of that document alone, `Ids can't be empty`. In a cluster, a request with a number as `_id` could miss documents of other nodes; it now finds them.

In the action lines of `_bulk`:

| In an action line | 22.x | 23.0 |
|---|---|---|
| `"_id": null`, also `_index`, `routing` and `pipeline` | the text "null" | none |
| `"_id": [1]`, or any other list or object | read as its JSON | `Malformed action/metadata line [1], expected a simple value for field [_id] but found [START_ARRAY]` |
| `"_id": ""` in `index` and `create` | a document without a name | `if _id is specified it must not be empty`, for that item |

And in the actions of `POST /_aliases`:

| In an action | 22.x | 23.0 |
|---|---|---|
| `alias` beside `aliases`, or `index` beside `indices` | both counted | `Only one of [alias] and [aliases] is supported` |
| `"must_exist": "x"` | passed over | a 400 that names the field |
| `"aliases": [1]` | a 400 | the alias `1` |

And in a query:

| In a query | 22.x | 23.0 |
|---|---|---|
| A field without a name, as in `{"term": {"": "x"}}` | found nothing | `field name is null or empty` |
| `"tie_breaker": 1.5` in `multi_match` and `query_string` | worked | `tieBreakerMultiplier must be in [0, 1]` |
| `"format": null` in `range` | none | `Can't get text on a VALUE_NULL` |
| `"max_expansions": 1.5` in `match_phrase_prefix` | a 400 | read as 1 |
| A list or an object where one value belongs, as in `"minimum_should_match": []` | often passed over | a 400 that names the parameter |
| `"lenient": 1`, and other numbers for flags | read as a text | `Current token (VALUE_NUMBER_INT) not of boolean type` |

And in dates read with a pattern such as `uuuu-MM-dd E`:

| In a document or a query | 22.x | 23.0 |
|---|---|---|
| `2026-02-03 Mon`, a Tuesday | read, the weekday passed over | `failed to parse date field [2026-02-03 Mon] with format [uuuu-MM-dd E]` |
| The same part twice with two values, as in `yyyy uuuu` | the last one | the same error |

In the ingest processors `date` and `date_index_name`, a local time that clocks skip in spring moves on by the hour they skip: 03:30 on 29 March 2026 in Helsinki is 04:30, where 22.x read 04:00.

Documents that are already indexed keep their dates.

## What to do

- **Pages by score with `search_after`:** add a field that tells hits with the same score apart, as in `"sort": ["_score", {"id": "asc"}]`. Without one, hits could be skipped or shown twice.
- **Clients of Elasticsearch that send `include_unmapped`:** leave it out. It had no effect.
