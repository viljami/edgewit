---
title: Parents and children
description: Keep products and their offers as documents of their own with a join field, and search or count one by the other.
---

A shop search compares prices. The kettle's description changes once a year, its offers every few minutes. With a `join` field
(14.9.0) each offer is a document of its own that knows its product.

```bash
curl -X PUT 'localhost:9200/market' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {
    "name": {"type": "text"}, "shop": {"type": "keyword"}, "price": {"type": "float"}, "in_stock": {"type": "boolean"},
    "kind": {"type": "join", "relations": {"product": "offer"}}
  }}
}'
curl -X POST 'localhost:9200/market/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "kettle"}}
{"name": "Steel kettle", "kind": "product"}
{"index": {"_id": "lamp"}}
{"name": "Desk lamp", "kind": "product"}
{"index": {"_id": "k1", "routing": "kettle"}}
{"shop": "north", "price": 39.5, "in_stock": true, "kind": {"name": "offer", "parent": "kettle"}}
{"index": {"_id": "k2", "routing": "kettle"}}
{"shop": "south", "price": 34, "in_stock": false, "kind": {"name": "offer", "parent": "kettle"}}
{"index": {"_id": "l1", "routing": "lamp"}}
{"shop": "north", "price": 22, "in_stock": true, "kind": {"name": "offer", "parent": "lamp"}}
'
```

The `routing` puts an offer in the shard of its product. Without one, a child is refused: `[routing] is missing for join field [kind]`.

A new price touches the offer alone:

```bash
curl -X POST 'localhost:9200/market/_update/k1?routing=kettle&refresh=true' -H 'content-type: application/json' \
  -d '{"doc": {"price": 37}}'
```

## Search one by the other

| Question | Query | Finds |
|---|---|---|
| Which products are in stock for less than 38? | `has_child` | `kettle`, `lamp` |
| Which offers are there for a kettle? | `has_parent` | `k1`, `k2` |
| Which offers has the product `kettle`? | `parent_id` | `k1`, `k2` |

```json
POST /market/_search
{"query": {"has_child": {
  "type": "offer",
  "query": {"bool": {"filter": [{"term": {"in_stock": true}}, {"range": {"price": {"lt": 38}}}]}},
  "inner_hits": {"_source": ["shop", "price"]}
}}}

{"query": {"has_parent": {"parent_type": "product", "query": {"match": {"name": "kettle"}}}}, "sort": ["price"]}

{"query": {"parent_id": {"type": "offer", "id": "kettle"}}}
```

`inner_hits` shows the offers that matched below each product: `north` at 37 for the kettle.

- **How many:** `"min_children": 2` asks for products with two matching offers or more, `max_children` for no more than that many.
- **Which first:** every product scores 1. `"score_mode": "max"` gives it the score of its best offer (`sum`, `avg` and `min` work too),
  and `"score": true` in `has_parent` hands the product's score to its offers.

## Count over both

```json
POST /market/_search
{"size": 0, "query": {"match": {"name": "kettle"}}, "aggs": {
  "offers": {"children": {"type": "offer"}, "aggs": {
    "cheapest": {"min": {"field": "price"}},
    "shops": {"terms": {"field": "shop"}}
  }}
}}
```

The search finds one product, and `offers` counts its 2 offers, the cheapest at 34. `{"parent": {"type": "offer"}}` goes the other
way: from the offers of the shop `north` to the 2 products they are for.

## More than two levels

```json
"relations": {"question": ["answer", "comment"], "answer": "vote"}
```

A vote names its answer as `parent`, and takes the `routing` of the question at the top, since all three must be in one shard.
A mapping update may add relations; it cannot take one away.

## `join` or `nested`

| | `join` | [`nested`](../mappings/#lists-of-objects) |
|---|---|---|
| The parts are | documents of their own | objects inside a document |
| One of them changes | that document is written | the whole document is written |
| Per index | one field, one shard per family | 50 fields |

On a million documents, 200,000 of them parents, `has_child` takes 6 ms when 800 children match and 22 ms when all
800,000 do (20.2.1; 252 ms before 19.13.1). A `filter` inside the query keeps it at the lower end.

## With roles

A role that hides [documents](../users-and-roles/) hides them here too: a product is not found by an offer the user may not see. A role
that shows only some fields must name the `join` field and the hidden field of its parents, `kind` and `kind#product`.
