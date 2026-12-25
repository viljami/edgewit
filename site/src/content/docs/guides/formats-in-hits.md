---
title: Dates and numbers in hits
description: Show the dates and numbers of a hit as 01.03.2026 or 1,234.50, with fields and docvalue_fields.
---

A shop keeps its orders with the time in the offset of the till, and the total as a number:

```sh
curl -X PUT localhost:9200/orders -H 'Content-Type: application/json' -d '{
  "mappings": { "properties": {
    "customer": { "type": "keyword" },
    "tags": { "type": "keyword" },
    "total": { "type": "double" },
    "at": { "type": "date" }
  } }
}'

curl -X PUT 'localhost:9200/orders/_doc/1?refresh=true' -H 'Content-Type: application/json' -d '{
  "customer": "Aino", "tags": ["gift", "express", "gift"], "total": 1234.5, "at": "2026-03-01T17:45:00+02:00"
}'
```

Its web page wants neither. `fields` and `docvalue_fields` each take a `format`:

```sh
curl 'localhost:9200/orders/_search?filter_path=hits.hits.fields' -H 'Content-Type: application/json' -d '{
  "_source": false,
  "fields": ["customer", "tags", { "field": "at", "format": "dd.MM.yyyy HH:mm" }],
  "docvalue_fields": [{ "field": "total", "format": "#,##0.00" }]
}'
```

```json
{ "hits": { "hits": [ { "fields": {
  "at": ["01.03.2026 15:45"],
  "customer": ["Aino"],
  "tags": ["gift", "express", "gift"],
  "total": ["1,234.50"]
} } ] } }
```

Dates show in UTC. Every value is in a list, because a field may have several.

## Which of the two

| | `fields` | `docvalue_fields` |
|---|---|---|
| Reads | the document as it was sent | the column that sorts and aggregations use |
| `tags` above | `gift`, `express`, `gift` | `express`, `gift`: sorted, each once |
| `text` fields | shown | 400 |
| `format` | dates, `geo_point` (`wkt`, `geojson`), `token_count` | dates and numbers |
| A field named twice | shows once, as the last one says | shows both lists, one after the other |

## Patterns for numbers

They are Java's `DecimalFormat`, as in the [aggregations](../aggregations/). For `1234.5`:

| `format` | Shows | |
|---|---|---|
| `0` | `1234` | a tie goes to the even neighbour |
| `0.0#` | `1234.5` | `0` always shows a digit, `#` only when there is one |
| `#,##0.00` | `1,234.50` | in groups of three |
| `0%` | `123450%` | times 100 |
| `0.00E0` | `1.23E3` | scientific |
| `€0.00` | `€1234.50` | other letters show as they are |

A `long` shows all its digits: `9007199254740993` is not rounded to a double. An `unsigned_long` stays a number, whatever the pattern.

## Patterns for dates

They are the names and patterns of a [date's `format`](../mappings/#date-formats). Mind the case: `MM` is the month and `mm` the minute, `HH` counts to 23 and `hh` to 12. A pattern that
no date has is a 400 in `fields`, `docvalue_fields`, `range` queries and aggregations:

```json
{ "type": "illegal_argument_exception", "reason": "Invalid format: [dd.MM.yyyy hh:mm tt]: Unknown pattern letter: t" }
```
