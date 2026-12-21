---
title: Mappings
description: Explicit field types, date formats, and how dynamic mapping types the fields you did not declare.
---

Edgewit reads mappings as OpenSearch does: the same field types, parameters, errors and `GET /{index}/_mapping`
output. This page covers the choices that shape what you get when you index data you did not describe first. The
[compatibility page](../../reference/compatibility/) lists every supported type and parameter.

## Exact types or quick starts

Edgewit keeps OpenSearch's defaults, which lean towards exact types:

- `dynamic: true`: a field you did not declare is added on first use. A JSON number becomes `long` or `float`, a
  boolean `boolean`, an object `object`, and a string `text` with a `keyword` subfield.
- `date_detection: true`: a string that is not a number but reads as a date becomes a `date`. The default formats
  are `strict_date_optional_time` (`2025-05-26`, `2025-05-26T13:04:05Z`) and `yyyy/MM/dd HH:mm:ss` or `yyyy/MM/dd`.
- `numeric_detection: false`: a number sent as a string (`"42"`) stays text.

When you want exactness, declare the fields, or set `dynamic: strict` so a field you did not declare is refused. When
you want a quick start with data that sends numbers as strings, turn numeric detection on.

## Numeric detection for every new index

One index template does it for every index created after it:

```json
PUT /_index_template/numbers-in-strings
{
  "index_patterns": ["*"],
  "priority": 0,
  "template": { "mappings": { "numeric_detection": true } }
}
```

A template whose patterns are more specific and whose `priority` is higher still wins for its indices, and two
templates with overlapping patterns may not share a priority, so keep this one at the lowest. Then
`{"count": "42", "price": "19.99"}` maps `count` as `long` and `price` as `float`. Detection follows Java's
number syntax, as OpenSearch does: `"5d"` and `" 5"` are floats, `"0x10"` and `"1_000"` stay text. A string that
was detected as a number but does not fit (`"Infinity"` in a `float`) refuses the document, and nothing is mapped.

To try it on one index only, put the same `mappings` in its create body, or change an existing index with
`PUT /{index}/_mapping` and `{"numeric_detection": true}`. Fields that are already mapped keep their types.

## Date formats

A date field's `format` takes OpenSearch's built-in names `strict_date_optional_time`, `date_optional_time`,
`strict_date_time`, `epoch_millis` and `epoch_second`, and Java patterns, joined with `||`:

```json
PUT /readings
{
  "mappings": {
    "properties": {
      "measured": { "type": "date", "format": "dd.MM.yyyy HH:mm||dd.MM.yyyy||epoch_millis" }
    }
  }
}
```

Patterns read and write dates exactly as OpenSearch does. `MM` is exactly two digits and `M` any number of digits,
`MMM` is `Jan`, `[ HH:mm]` is an optional part, and `Z` is an offset such as `+0200` (`XXX` reads `+02:00` or `Z`).
A pattern Java would refuse gets OpenSearch's error, such as `Invalid format: [yyyy-bb]: Unknown pattern letter: b`.

To detect your own date formats in new string fields, replace the defaults with `dynamic_date_formats`:

```json
PUT /events
{
  "mappings": { "dynamic_date_formats": ["MM/dd/yyyy", "dd-MM-yyyy"] }
}
```

`"05/26/2025"` then maps as a `date` with `"format": "MM/dd/yyyy"`, and `"2025-05-26"` stays text, because it
matches neither format. `"date_detection": false` turns date detection off.

## Dynamic templates

Dynamic templates choose the mapping of a new field by its name, its path or the type detection gave it. They are
checked in order, and the first that matches wins:

```json
PUT /sensors
{
  "mappings": {
    "dynamic_templates": [
      { "ids":     { "match": "*_id", "mapping": { "type": "keyword" } } },
      { "tags":    { "path_match": "tags.*", "mapping": { "type": "keyword" } } },
      { "counts":  { "match_mapping_type": "long", "mapping": { "type": "integer" } } },
      { "strings": { "match_mapping_type": "string", "mapping": { "type": "keyword", "ignore_above": 1024 } } }
    ]
  }
}
```

`{"device_id": 7, "tags": {"room": "attic"}, "count": 3, "note": "ok"}` then maps `device_id`, `tags.room` and
`note` as `keyword` and `count` as `integer`.

- `match` and `unmatch` test the field's name, `path_match` and `path_unmatch` its full path (`tags.room`), with `*`
  wildcards. With `"match_pattern": "regex"` they are regular expressions that must match the whole name.
- `match_mapping_type` is the detected type: `string`, `long`, `double`, `boolean`, `date`, `object`, or `*` for any.
  With numeric detection on, `"12"` is a `long`; a string that reads as a date is a `date`.
- In the `mapping`, `{name}` is the field's name and `{dynamic_type}` the type it would have had. A mapping
  without `type` gets that type. A date template without `format` keeps the format detection found.
- An object matches too: `{"match": "raw", "mapping": {"type": "object", "enabled": false}}` keeps `raw` in
  `_source` without mapping anything in it.

`PUT /{index}/_mapping` with `dynamic_templates` replaces the whole list. Index and component templates merge them
by name, as OpenSearch does, so a catch-all template can carry shared rules and a more specific one add its own.

### Only what a template maps

Two values of `dynamic` map a new field only when a template matches it:

- `"dynamic": "strict_allow_templates"` refuses a document with any other new field, as `strict` does.
- `"dynamic": "false_allow_templates"` keeps any other new field in `_source` without mapping it, as `false` does.

Use them to accept only the fields you planned for, with the types you chose, without listing every field.
