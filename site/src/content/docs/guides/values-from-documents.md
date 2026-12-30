---
title: Filters with values from documents
description: Filter by a list that is kept in another document or index, with a terms lookup.
---

Ann follows 800 people. Her timeline shows what they wrote. The application could send 800 names with each search, or say where they are (17.1.0):

```bash
curl -X PUT 'localhost:9200/posts' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {"author": {"type": "keyword"}, "text": {"type": "text"}}}
}'
curl -X POST 'localhost:9200/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_index": "users", "_id": "ann"}}
{"follows": ["bo", "cy"], "team": "north"}
{"index": {"_index": "users", "_id": "bo"}}
{"follows": ["di"], "team": "north"}
{"index": {"_index": "posts", "_id": "1"}}
{"author": "bo", "text": "First snow"}
{"index": {"_index": "posts", "_id": "2"}}
{"author": "di", "text": "Still raining"}
'
```

```json
POST /posts/_search
{"query": {"bool": {"filter": {"terms": {"author": {"index": "users", "id": "ann", "path": "follows"}}}}}}
```

Post `1` is found. When Ann follows somebody else, only her document changes, and the next search sees it without a refresh.

| Parameter | |
|---|---|
| `index` | the index with the values |
| `id` | the document |
| `path` | the field with the values, such as `follows` or `friends.name` |
| `routing` | the document's `routing`, if it has one |
| `query` | in the place of `id`: every document that it finds |

A document that is missing, or has no such field, gives no values, and the filter finds nothing. A missing index is a 404.

## From the hits of a query

`query` collects the values of all its hits. This finds what anybody in the north team follows:

```json
POST /posts/_search
{"query": {"terms": {"author": {
  "index": "users", "path": "follows", "query": {"term": {"team.keyword": "north"}}
}}}}
```

The query sees what is refreshed, and may have a lookup itself. It may find 10,000 documents, or 65,536 when `index.max_result_window` of their index allows as many. When it finds more, the search is
refused with a 400, as a filter that lacks values would hide documents.

## A hundred thousand numbers

A [Roaring bitmap](https://roaringbitmap.org) is a set of whole numbers in a few bytes, and there are libraries for it in most languages. 100,000 numbers below a million take 689 KB as
JSON and 169 KB as a bitmap in Base64. The products that Ann owns, 17, 23 and 4711, in Python with `pyroaring`:

```python
base64.b64encode(BitMap([17, 23, 4711]).serialize())  # OjAAAAEAAAAAAAIAEAAAABEAFwBnEg==
```

`"value_type": "bitmap"` says that this is the one value of the list (since 37.2.0). `number` is an `integer` field:

```json
POST /products/_search
{"query": {"terms": {"number": ["OjAAAAEAAAAAAAIAEAAAABEAFwBnEg=="], "value_type": "bitmap"}}}
```

A bitmap can wait in a document too, in a field of type `binary` with `"store": true`:

```bash
curl -X PUT 'localhost:9200/owned' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {"products": {"type": "binary", "store": true}}}
}'
curl -X PUT 'localhost:9200/owned/_doc/ann' -H 'content-type: application/json' -d '{
  "products": "OjAAAAEAAAAAAAIAEAAAABEAFwBnEg=="
}'
```

```json
POST /products/_search
{"query": {"bool": {"must_not": {"terms": {
  "number": {"index": "owned", "id": "ann", "path": "products", "store": true}, "value_type": "bitmap"
}}}}}
```

That finds what she does not own yet. An `integer` field takes a bitmap of 32-bit numbers, a `long` field one of 64-bit numbers (`BitMap64`, `Roaring64NavigableMap.serializePortable`); other
types take none. One bitmap counts as one of the 65,536 values.

## Good to know

- Documents are read with the rights of the user who searches.
- A `terms` takes 65,536 values (`index.max_terms_count`), however they come.
- A lookup works in searches, `_count`, `_explain`, `_validate/query`, `_delete_by_query` and `_update_by_query`. In a [saved query](../saved-searches/), a filtered alias or a role, write the values out.
