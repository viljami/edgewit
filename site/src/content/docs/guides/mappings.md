---
title: Mappings
description: Explicit field types, date formats, and how dynamic mapping types the fields you did not declare.
---

Edgewit reads mappings as OpenSearch does: the same field types, parameters, errors and `GET /{index}/_mapping`
output. This page covers the choices that shape what you get when you index data you did not describe first. The
[compatibility page](../../reference/compatibility/) lists every supported type and parameter.

## What a new field becomes

The defaults are OpenSearch's:

- `dynamic: true`: a field you did not declare is added on first use. A JSON number becomes `long` or `float`, a
  boolean `boolean`, an object `object`, and a string `text` with a `keyword` subfield.
- `date_detection: true`: a string that is not a number but reads as a date becomes a `date`. The default formats
  are `strict_date_optional_time` (`2025-05-26`, `2025-05-26T13:04:05Z`) and `yyyy/MM/dd HH:mm:ss` or `yyyy/MM/dd`.
- `numeric_detection: false`: a number sent as a string (`"42"`) stays text.

To refuse fields you did not declare, set `dynamic: strict`. To take numbers that arrive as strings, turn numeric
detection on.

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

## Decimals in less space

Two number types round what you index, and keep `_source` as you sent it:

| Type | Keeps | 79.99 becomes |
|---|---|---|
| `half_float` | about three digits, at most 65504 | 80 |
| `scaled_float` with `"scaling_factor": 100` | two decimals | 79.99 |
| `scaled_float` with `"scaling_factor": 10` | one decimal | 80 |

```json
PUT /products
{
  "mappings": {
    "properties": {
      "price": { "type": "scaled_float", "scaling_factor": 100 },
      "rating": { "type": "half_float" }
    }
  }
}
```

Queries, sorts and aggregations work on the rounded number. A `term` query rounds its value the same way, so
`{"term": {"price": 79.989}}` finds 79.99. A range on a `half_float` does not: `{"gte": 0.1}` misses a 0.1, which the
field keeps as 0.09998. Pick `scaled_float` where exact limits matter.

`scaling_factor` is fixed once the field is mapped. To change it, reindex into a new index.

## Counters past a long

A `long` ends at 9223372036854775807. Byte counters, hashes and ids that go higher fit in `unsigned_long`, which holds whole numbers
from 0 to 18446744073709551615:

```json
PUT /interfaces
{
  "mappings": {
    "properties": {
      "octets": { "type": "unsigned_long" }
    }
  }
}
```

Queries, sorts and bucket keys compare every digit: `{"term": {"octets": 18446744073709551614}}` does not find 18446744073709551615.
Metrics such as `sum` and `max` answer with a double, which keeps about 16 digits, and with its text beside it, such as
`"value_as_string": "1.8446744073709552E19"` (24.0.0).

Send the largest numbers as strings (`"18446744073709551615"`) if your client reads JSON numbers as doubles, as JavaScript does.

## Dates to the nanosecond

A `date` keeps milliseconds. Log lines written within the same millisecond keep their order in a `date_nanos` field:

```json
PUT /traces
{
  "mappings": {
    "properties": {
      "at": { "type": "date_nanos" }
    }
  }
}
```

`{"range": {"at": {"gt": "2026-02-03T10:20:30.123456788Z"}}}` finds a line of `…789Z`, and a sort shows `1770114030123456789`.
The dates go from 1970 to April 2262; one outside is refused.

The default format shows milliseconds. Ask for more digits with
`"docvalue_fields": [{"field": "at", "format": "strict_date_optional_time_nanos"}]`.
Aggregations count in milliseconds, as in OpenSearch.

To sort `date` and `date_nanos` indices together, add `"numeric_type": "date_nanos"` to the sort.

## A second name for a field

Dashboards that ask for `source.ip` work on an index that calls it `client_addr` once the mapping has an `alias`:

```json
PUT /access-logs/_mapping
{
  "properties": {
    "source": {
      "properties": {
        "ip": { "type": "alias", "path": "client_addr" }
      }
    }
  }
}
```

It finds the documents that are there already. Queries, sorts, aggregations, `highlight` and `fields` take either name, and the
answer uses the one you asked with. Documents keep the field's own name: `_source` shows `client_addr`, and a document with a
`source.ip` is refused.

After a rename, point the alias at the new field with the same request and another `path`.

## An object with unknown keys

Kubernetes labels, HTTP headers and user tags bring new keys every day, and each one would become a field of the mapping. A
`flat_object` takes the whole object as one:

```json
PUT /pods
{
  "mappings": {
    "properties": {
      "labels": { "type": "flat_object" }
    }
  }
}

PUT /pods/_doc/1
{ "labels": { "app": "checkout", "team": { "name": "payments", "floor": 3 } } }
```

| Query | Finds |
|---|---|
| `{"term": {"labels": "payments"}}` | pods with that value under any key |
| `{"term": {"labels.team.name": "payments"}}` | pods of that team |
| `{"prefix": {"labels.app": "check"}}` | apps that start with `check` |
| `{"exists": {"field": "labels.app"}}` | pods with an `app` |

Every value is a keyword: `Payments` is not `payments`, and `3` sorts after `12`. You can sort and aggregate by a path
such as `labels.app`, not by `labels` itself. After 10,000 different keys the mapping still has one field.
One document can have up to 100,000 different paths; one with more is refused.

A role whose field-level security hides `labels.secret` cannot search `labels` at all, because a search of `labels` would find the
secret. It still sees the other labels in `_source`.

## Shapes on the map

A `geo_shape` field holds an area, a line or a point, as GeoJSON or as text (WKT). Give each delivery zone its area:

```json
PUT /zones
{ "mappings": { "properties": { "area": { "type": "geo_shape" } } } }

PUT /zones/_doc/harbour
{ "area": "POLYGON ((24.94 60.15, 24.98 60.15, 24.98 60.17, 24.94 60.17, 24.94 60.15))" }
```

Then ask which zones have a place in them:

```json
GET /zones/_search
{ "query": { "geo_shape": { "area": { "shape": { "type": "point", "coordinates": [24.955, 60.155] } } } } }
```

`relation` says how a document's shape lies to that of the query:

| `relation` | The document's shape |
|---|---|
| `intersects` (default) | has a place in common with the query's |
| `disjoint` | has none |
| `within` | is all inside it |
| `contains` | has all of it inside |

It works the other way round too. With the place of each van in a `geo_point`, this finds the vans in the harbour zone,
whose area Edgewit reads from the document:

```json
GET /vans/_search
{ "query": { "geo_shape": { "place": { "indexed_shape": { "index": "zones", "id": "harbour", "path": "area" } } } } }
```

- Longitude comes first: `[24.955, 60.155]`, and `24.955 60.155` in a text.
- The last place of an area's edge repeats the first. `"coerce": true` on the field closes an open edge.
- An area can have up to 100,000 corners.
- An area whose sides cross each other is a 400. `"ignore_malformed": true` skips it and indexes the rest of the document.
- Every match scores 0, as in OpenSearch, unless the query has a `boost`.
- The caller needs the right to read the document of an `indexed_shape`, and sees no more of it than elsewhere.

## Places on a floor plan

`geo_point` and `geo_shape` know only the Earth, whose longitude ends at 180. For a warehouse, a game board or a drawing, use
`xy_point` and `xy_shape` (22.8.0), whose coordinates are plain numbers in any unit:

```json
PUT /robots
{ "mappings": { "properties": { "at": { "type": "xy_point" } } } }

PUT /robots/_doc/r2?refresh=true
{ "at": { "x": 1250, "y": 480.5 } }

GET /robots/_search
{ "query": { "xy_shape": { "at": { "shape": "POLYGON ((1000 0, 2000 0, 2000 900, 1000 900, 1000 0))" } } } }
```

- A point can also be `[1250, 480.5]`, `"1250,480.5"`, WKT or GeoJSON, and a field can have a list of them.
- An `xy_shape` holds lines and areas. The `xy_shape` query takes the four relations of the table above on one, and an
  `indexed_shape`. On an `xy_point` it takes areas, and `intersects` only.
- A circle's `radius` is in the units of the map: `"radius": "5"`.
- Numbers keep about seven digits: 16,777,217 becomes 16,777,216.

## Opening hours, bookings and other ranges

A field can hold a range instead of one value: `integer_range`, `long_range`, `float_range`, `double_range`, `date_range` or
`ip_range`. A booking has the time it lasts:

```json
PUT /bookings
{ "mappings": { "properties": { "room": { "type": "keyword" }, "time": { "type": "date_range" } } } }

PUT /bookings/_doc/1
{ "room": "Aalto", "time": { "gte": "2026-05-04T09:00", "lt": "2026-05-04T11:00" } }
```

To see whether the room is free from 10:30 to 12:00, look for bookings that share a moment with that time. This one does:

```json
GET /bookings/_search
{ "query": { "bool": { "filter": [
  { "term": { "room": "Aalto" } },
  { "range": { "time": { "gte": "2026-05-04T10:30", "lt": "2026-05-04T12:00" } } }
] } } }
```

`relation` asks for something else:

| `relation` | The document's range |
|---|---|
| `intersects` (default) | has a value in common with the query's |
| `within` | is all inside it |
| `contains` | has all of it inside |

A `term` finds the ranges around one value. With firewall rules in an `ip_range`, this finds those about one address:

```json
PUT /rules
{ "mappings": { "properties": { "source": { "type": "ip_range" } } } }

PUT /rules/_doc/office
{ "source": "10.0.0.0/8" }

GET /rules/_search
{ "query": { "term": { "source": "10.20.30.40" } } }
```

- Without `gte` or `gt` a range has no start, without `lte` or `lt` no end.
- A list gives a document several ranges. One that matches is enough.
- A range that ends before it starts is a 400. `"ignore_malformed": true` skips it and indexes the rest of the document.
- Ranges can be counted (`value_count`, `cardinality`, `missing`) and put in a [histogram](../aggregations/#how-busy-each-hour-is), not
  sorted.
- A query takes longer the more different ranges start before its end: 34 ms for a million in one shard.

## Log lines

Two types come with templates made for logs, and work as they are:

- **`match_only_text`** is `text` where each word scores 1. A line that repeats `error` five times ranks like one that says it once.
  Analyzers, phrases and highlighting are those of `text`, and so is the size on disk.
- **`wildcard`** is a `keyword` for patterns: `{"wildcard": {"path": "*/checkout/*.js"}}`. A pattern reads the distinct values of
  the field, so it is fast on a thousand paths, and slower on a million different log lines. For words in long lines, use `text`.

## How many words

A `token_count` field indexes how many words its analyzer finds, so a search can ask for short titles or long reviews. It is
mostly a sub-field:

```json
{"mappings": {"properties": {"title": {"type": "text", "fields": {
  "words": {"type": "token_count", "analyzer": "standard"}}}}}}
```

`{"range": {"title.words": {"lte": 3}}}` finds the titles of up to three words. Queries, sorting and aggregations treat it as an
`integer`. A word that a stop filter leaves out counts, unless `"enable_position_increments": false`.

## Version numbers

As a `keyword`, `2.10.0` comes before `2.9.1`. A `version` field knows better:

```json
{"mappings": {"properties": {"agent": {"type": "version"}}}}
```

`{"range": {"agent": {"gte": "2.9.0", "lt": "3.0.0"}}}` finds the agents of 2.9 and later that are not on 3.0 yet, and `"sort": ["agent"]` puts
`1.0.0-rc.1` before `1.0.0`, and `1.0.0` before `1.0.1`.

- A value has three numbers: `2.10` and `v2.10.0` are refused. A pre-release (`-rc.1`) and a build (`+b5`) may follow.
- `{"term": {"agent": "2.10.0"}}` finds that version alone, not `2.10.0+b5`. `{"prefix": {"agent": "2."}}` finds all of 2.x.
- The build does not count in a range or a sort. The words of a pre-release compare letter by letter: `rc.10` comes before `rc.2`.
- Sort values and bucket keys are the text that puts versions in order, with 20 digits for each number. Read the version itself
  from `_source` or `fields`.

## One value for the whole index

A `constant_keyword` has its value in the mapping, and every document of the index has it:

```json
{"mappings": {"properties": {"env": {"type": "constant_keyword", "value": "prod"}}}}
```

With one such field in each index, `{"term": {"env": "prod"}}` over `logs-*` picks indices by what they are instead of by their
names. Documents need not send the field; one that sends another value is refused. The value never changes.

A field added to an index that has documents counts from the next write: run `POST /logs/_update_by_query` to give it to the older ones.

## Numbers to rank by

Two articles match a search for *coffee* equally well. The one that people click should come first. A `rank_feature` holds such a
number, and `rank_features` an object of them, one for each topic, tag or language:

```json
{"mappings": {"properties": {
  "title": {"type": "text"},
  "clicks": {"type": "rank_feature"},
  "load_ms": {"type": "rank_feature", "positive_score_impact": false},
  "topics": {"type": "rank_features"}}}}
```

```json
{"title": "Coffee in Lisbon", "clicks": 950, "load_ms": 240, "topics": {"coffee": 3, "travel": 8}}
```

The query `rank_feature` in a `should` adds to the score of the words:

```json
{"query": {"bool": {
  "must": {"match": {"title": "coffee"}},
  "should": {"rank_feature": {"field": "clicks"}}}}}
```

An article with 950 clicks gains 0.90, one with 12 clicks 0.10. `"field": "topics.travel"` ranks by one name of the object. The
function says how a number S becomes a score:

| Function | Score | Use it when |
|---|---|---|
| `saturation` (default) | `S / (S + pivot)`, below 1 | more is better, up to a point; without `pivot`, it is the mean of the shard |
| `log` | `ln(scaling_factor + S)` | the numbers differ by powers of ten |
| `sigmoid` | `S^exponent / (S^exponent + pivot^exponent)`, below 1 | you have trained `pivot` and `exponent` |
| `linear` | `S` | the number is a score already |

`boost` multiplies it. To rank by many names at once, each with a weight, use [`neural_sparse`](../sparse-search/).
With `"positive_score_impact": false`, less is better, as for a loading time; `log` is refused there.

A number must be above 0, and a document has one per field. The index keeps it to 0.4 %. These fields only rank: to sort, filter or
aggregate by clicks, add a [sub-field](#one-value-read-in-several-ways) of type `long`.

## Bytes

A `binary` field keeps Base64, such as a thumbnail, in `_source`, and nothing searches it. Set `"doc_values": true` to have Edgewit
check the Base64, find documents that have the field with `exists`, and show it in `docvalue_fields`.

## Date formats

A date field's `format` takes OpenSearch's
[built-in names](https://docs.opensearch.org/latest/field-types/supported-field-types/date/#built-in-formats) and Java patterns,
joined with `||`:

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

Some of the 83 names, and what they write for the same instant:

| Name | Writes |
|---|---|
| `strict_date_optional_time` (the default, with `epoch_millis`) | `2026-02-03T10:20:30.500Z` |
| `basic_date` | `20260203` |
| `date_hour_minute` | `2026-02-03T10:20` |
| `ordinal_date` | `2026-034` |
| `week_date` | `2026-W06-2` |
| `epoch_second` | `1770114030.5` |

A `strict_` name wants every digit (`2026-02-03`); the same name without it also reads `2026-2-3`.

Patterns read and write dates exactly as OpenSearch does. `MM` is exactly two digits and `M` any number of digits,
`MMM` is `Jan`, `YYYY-'W'ww` is a week such as `2026-W06`, `[ HH:mm]` is an optional part, and `Z` is an offset such as `+0200` (`XXX` reads `+02:00` or `Z`).
A pattern Java would refuse gets OpenSearch's error, such as `Invalid format: [yyyy-bb]: Unknown pattern letter: b`.

Letters beyond the usual ones (23.0.0), with what they write for the same instant:

| Pattern | Writes |
|---|---|
| `uuuu-MM-dd'T'HH:mm[VV]` | `2026-02-03T10:20Z`, and reads `2026-02-03T10:20Europe/Helsinki` |
| `yyyy 'Q'Q` | `2026 Q1` |
| `yyyy-MM-dd kk:mm OOOO` | `2026-02-03 10:20 GMT` |
| `d.M.yyyy G` | `3.2.2026 CE` |

With `uuuu` for the year, the parts of a date have to agree: `uuuu-MM-dd E` refuses `2026-02-03 Mon`, because that day is a Tuesday. `yyyy-MM-dd E` passes over the weekday, as in OpenSearch.
Three forms are not read: `B`, `v` and `zzzz`.

### Months in another language

`locale` names the language of months and weekdays (13.0.0):

```json
PUT /laskut
{
  "mappings": { "properties": {
    "paid": { "type": "date", "format": "d. MMMM yyyy", "locale": "fi" } } }
}

PUT /laskut/_doc/1
{ "paid": "3. helmikuuta 2026" }
```

Searches, `fields` and bucket keys read and write the same names. `locale` also decides on which day a week of `YYYY-ww` starts: Monday
in `fi`, Sunday in `en-US`. The names are those of Java 25, which OpenSearch 3.10.1 comes with, for 188 languages.

Without a `locale`, months are `Jan` to `Dec` and weekdays `Mon` to `Sun`, also for `MMMM` and `EEEE`. For `February`, set `"locale": "en"`.

### Your own formats in new fields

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

## Searching in your language

A language analyzer reduces words to their stem, so a search for `talo` finds `taloissamme`. Edgewit has all 35 of
OpenSearch's:

| Since | Analyzers |
|---|---|
| 9.0.0 | `thai` |
| 7.1.0 | `brazilian`, `cjk`, `galician`, `greek` |
| 4.1.0 | `arabic`, `bengali`, `bulgarian`, `czech`, `hindi`, `indonesian`, `latvian`, `persian`, `sorani` |
| 4.0.0 | `french`, `german`, `italian`, `portuguese`, `spanish`, `swedish` |
| 3.58.0 | `armenian`, `basque`, `catalan`, `estonian`, `lithuanian` |
| 3.57.0 | `danish`, `dutch`, `hungarian`, `irish`, `norwegian`, `romanian`, `russian`, `turkish` |
| 3.54.0 | `english`, `finnish` |

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/articles -H 'content-type: application/json' -d '{
  "mappings": {"properties": {
    "title": {"type": "text", "analyzer": "finnish"},
    "summary": {"type": "text", "analyzer": "english"}
  }}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/articles/_doc?refresh=true' -H 'content-type: application/json' \
  -d '{"title": "Kissoja taloissamme", "summary": "Running with cats"}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/articles/_search -H 'content-type: application/json' \
  -d '{"query": {"match": {"title": "talo"}}, "highlight": {"fields": {"title": {}}}}'
```

The hit's highlight is `Kissoja <em>taloissamme</em>`. `_analyze` with `"analyzer": "finnish"` shows the stems of any
text. Words such as `ja` and `the` are left out. `term`, `prefix` and `wildcard` queries look at the stems, not at the
words you wrote, as in OpenSearch.

Thai has no spaces between words, so `thai` finds them in a dictionary: a search for `แมว` (cat) finds `แมวนอนบนเก้าอี้`
(the cat sleeps on the chair). OpenSearch has another dictionary, and splits some compounds that Edgewit keeps, and the
other way round. If you search both, compare with `_analyze`.

A field's analyzer is fixed when the field is mapped. To use one of these on existing data, create a new index and copy
the documents with `_reindex`. In a cluster, upgrade every node first: a node of an older release does not know these
analyzers and would index its copy without stems.

Chinese and Japanese are written without spaces, so `cjk` has no stems. It indexes each pair of neighbouring Chinese,
Japanese or Korean characters: `東京都` becomes `東京` and `京都`. A search for one character finds only a character that
stands alone.

To choose the stop words, keep some words from being stemmed, or build an analyzer from your own parts, see
[Custom analyzers](../custom-analyzers/).

## One field for several

A search box looks for a name, whether it is a first name, a last name or a company. With `copy_to`, one field has the words of
all three (12.0.0):

```json
PUT /people
{ "mappings": { "properties": {
  "first":   { "type": "text", "copy_to": "name" },
  "last":    { "type": "text", "copy_to": "name" },
  "company": { "type": "keyword", "copy_to": "name" },
  "name":    { "type": "text" } } } }

PUT /people/_doc/1?refresh=true
{ "first": "Aino", "last": "Virtanen", "company": "Example Oy" }

GET /people/_search
{ "query": { "match": { "name": { "query": "aino example", "operator": "and" } } } }
```

The search reads one field instead of three, and `and` holds across them. `_source` stays as it was sent: `name` is in the index
only.

- A copy is not copied further.
- A copy must fit its field, as a value of your own must.
- All copies and sub-fields of a document may take 32 MiB, and 4 times its own size besides. A document past that is a 400.
- `copy_to` can change later. Documents that are there keep the copies they have until you write them again.

## One value, read in several ways

A product code is a number to sort by, and a text to search by its first digits. `fields` indexes one value as both. `text` fields
always had it; since 12.0.0 every type but objects and `flat_object` does:

```json
PUT /products
{ "mappings": { "properties": {
  "code":  { "type": "long",      "fields": { "text": { "type": "keyword" } } },
  "place": { "type": "geo_point", "fields": { "hash": { "type": "keyword" } } } } } }

PUT /products/_doc/1?refresh=true
{ "code": 4711, "place": "60.17,24.94" }

GET /products/_search
{ "query": { "prefix": { "code.text": "47" } }, "sort": "code" }
```

- A sub-field reads the value as it was sent, and its value must fit too, unless it has `ignore_malformed`.
- A `geo_point` gives its geohash, so a `prefix` query on `place.hash` finds what is near. A `completion` field gives its texts, and
  a `geo_shape`, an `xy_point` and an `xy_shape` nothing.
- You can add a sub-field later. Documents that are there have it once they are written again, for example with
  `_update_by_query`.
- In a cluster, upgrade every node first: an older release cannot read such a mapping.

## What stands for `null`

A `null` is not indexed, so no query finds it. `null_value` puts a value of your choice in its place (12.0.0):

```json
PUT /tickets
{ "mappings": { "properties": {
  "assignee": { "type": "keyword", "null_value": "nobody" } } } }

PUT /tickets/_doc/1?refresh=true
{ "assignee": null }

GET /tickets/_search
{ "query": { "term": { "assignee": "nobody" } } }
```

It works on numbers, dates, `boolean`, `ip`, `keyword`, `wildcard` and `geo_point`, and is fixed once the field is mapped. A document
without the field, or with an empty list, has no value still.

## How words count

A `text` field finds words, and scores a document by how often they occur, how rare they are and how long the text is. These
parameters change that, with the scores of OpenSearch (12.0.0):

| Parameter | Effect | Use it for |
|---|---|---|
| `"norms": false` | the length of the text does not count | tags, titles and names, where longer is not worse |
| `"index_options": "docs"` | how often a word occurs does not count either; phrases are refused | lists of words |
| `"similarity": "boolean"` | each word that is found counts 1, or its boost; or the name of [your own formula](#your-own-formula) | filters that need no ranking |
| `"boost": 2` | a match on the field counts twice as much | a title next to a body |
| `"index_phrases": true` | each pair of neighbouring words is indexed as one word more, so an exact phrase reads one list of documents in place of two | phrases of frequent words |
| `"index_prefixes": {}` | the first 2 to 5 letters of each word are indexed too (`min_chars`, `max_chars`), so `prefix` reads one word in place of all that begin so | search as you type |
| `"fielddata": true` | the field can be sorted by and aggregated on, word by word | the words that most documents have |

```json
PUT /articles
{ "mappings": { "properties": {
  "title": { "type": "text", "norms": false, "boost": 2 },
  "body":  { "type": "text", "index_phrases": true, "fielddata": true } } } }

PUT /articles/_doc/1?refresh=true
{ "title": "Brown bears", "body": "the quick brown fox" }

GET /articles/_search
{ "size": 0, "aggs": { "words": { "terms": { "field": "body" } } } }
```

The answer counts `brown`, `fox`, `quick` and `the` once each. To count whole texts instead, use a `keyword`
[sub-field](#one-value-read-in-several-ways): it reads from disk, while `fielddata` keeps the words in memory from the
first search on, up to a third of [`indices.breaker.fielddata.limit`](../configuration/#cluster-settings).

`boost`, `fielddata` and `norms: false` can be set on a field that exists. The others are fixed once the field is mapped.

### Your own formula

A seller names a product *Lamp lamp lamp lamp lamp*, and in a search for `desk lamp` it comes before *Oak desk lamp with a
dimmer*. Two numbers of BM25, the formula behind the scores, decide that:

- `k1` (1.2): how much a word gains when it is there again. With 0, once is as good as five times.
- `b` (0.75): how much a long text loses. With 0, the length does not count.

`index.similarity` sets them (19.11.0):

```sh
curl -X PUT localhost:9200/products -H 'content-type: application/json' -d '
{ "settings": { "similarity": { "default": { "type": "BM25", "k1": 0.3, "b": 0.3 } } },
  "mappings": { "properties": { "title": { "type": "text" } } } }'
curl -X POST 'localhost:9200/products/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{ "index": { "_id": "1" } }
{ "title": "Lamp lamp lamp lamp lamp" }
{ "index": { "_id": "2" } }
{ "title": "Desk lamp" }
{ "index": { "_id": "3" } }
{ "title": "Oak desk lamp with a dimmer" }
{ "index": { "_id": "4" } }
{ "title": "Oak desk" }
{ "index": { "_id": "5" } }
{ "title": "Floor cushion" }
'
curl 'localhost:9200/products/_search?q=title:(desk+lamp)&filter_path=hits.hits._id,hits.hits._score'
```

| `desk lamp` finds | `k1` 1.2, `b` 0.75 | `k1` 0.3, `b` 0.3 |
|---|---|---|
| Desk lamp | 0.59 | 0.85 |
| Oak desk lamp with a dimmer | 0.37, third | 0.79, second |
| Lamp lamp lamp lamp lamp | 0.41, second | 0.50, third |
| Oak desk | 0.29 | 0.43 |

`default` is for every `text` field without a `similarity`. Give a definition another name, and a field can take it with
`"similarity": "<name>"`.

To try other numbers on an index that you have, close it, change the setting, and open it again. Nothing is indexed anew:

```sh
curl -X POST localhost:9200/products/_close
curl -X PUT localhost:9200/products/_settings -H 'content-type: application/json' -d '
{ "index.similarity.default.k1": 0 }'
curl -X POST localhost:9200/products/_open
```

[`_rank_eval`](../measuring-a-ranking/) tells you whether the new order is better.

| `type` | Settings |
|---|---|
| `BM25` | `k1`, `b`; `discount_overlaps: false` counts synonyms in the length of a text |
| `boolean` | none |
| `DFR` | `basic_model` `g`, `if`, `in` or `ine`; `after_effect` `b` or `l`; `normalization` |
| `IB` | `distribution` `ll` or `spl`; `lambda` `df` or `ttf`; `normalization` |
| `DFI` | `independence_measure` `standardized`, `saturated` or `chisquared` |
| `LMDirichlet` | `mu` (2000) |
| `LMJelinekMercer` | `lambda` (0.1) |
| `LegacyBM25` | those of `BM25`, with scores `k1` + 1 times as high |
| `scripted` | `script` and `weight_script` in Painless (36.3.0) |

`normalization` is `no`, `h1`, `h2`, `h3` or `z`. All but the two BM25s and `boolean` score every document that matches, which takes
longer for frequent words.

#### A formula in Painless

With `scripted`, the formula is a [script](../scripts/). This one is the classic TF-IDF, which OpenSearch and Lucene had before BM25:

```sh
curl -X PUT localhost:9200/papers -H 'content-type: application/json' -d '{
  "settings": {"similarity": {"tfidf": {
    "type": "scripted",
    "weight_script": {"source": "double idf = Math.log((field.docCount + 1.0) / (term.docFreq + 1.0)) + 1.0; return query.boost * idf;"},
    "script": {"source": "weight * Math.sqrt(doc.freq) / Math.sqrt(doc.length)"}
  }}},
  "mappings": {"properties": {"title": {"type": "text", "similarity": "tfidf"}}}
}'
```

`weight_script` runs once for a word of a search, `script` once for each document that has it. They read

- `query.boost`,
- `field.docCount`, `field.sumDocFreq` and `field.sumTotalTermFreq`: how many documents have the field, and how many different words and words they have,
- `term.docFreq` and `term.totalTermFreq`: how many documents have the word, and how often,
- `doc.freq` and `doc.length`: how often this text has the word, and how many words it has,
- `weight`, what `weight_script` gave, or 1.

Edgewit tries the script when you create the index. A score below 0, one that falls when a word is there more often, and one that rises
with the length of the text are refused with the numbers that led to it.

## Fields you do not search

These parameters decide what a field can be used for. They work as in OpenSearch (3.52.1):

| Parameter | Effect |
|---|---|
| `"ignore_above": 256` on a `keyword` | a longer value stays in `_source` but is not found, counted or sorted by; strings mapped dynamically get 256 |
| `"normalizer": "lowercase"` on a `keyword` | `Foo` and `foo` are one value to queries, sorting and aggregations (7.12.0, see [Normalizers](../custom-analyzers/#normalizers)) |
| `"index": false` | the field is searched through its doc values, which is slower on large indices, and a large `keyword` is much faster to write (14.4.0); a `text` field cannot be searched at all |
| `"doc_values": false` | no sorting or aggregating on the field |
| `"coerce": false` on a number | `"5"` is refused, and so is `1.5` in an integer field; without it they are read as 5 and 1 (12.0.0). `"index.mapping.coerce": false` in the settings does so for every number field (13.0.0) |
| `"meta": {"unit": "ms"}` | nothing in Edgewit; `_field_caps` shows it to your tools (12.0.0) |

For large strings that you only read back, such as an original log line, set both to `false`: the value then costs no
more than its place in `_source` (7.4.0). Writes wait for a refresh, and this is what one takes for 2,000 `keyword`
values of 10 KB:

| Parameters | Refresh | The field can be |
|---|---|---|
| none | 2.8 s | searched, sorted, aggregated |
| `"index": false` | 0.08 s (14.4.0) | searched more slowly, sorted, aggregated |
| `"index": false, "doc_values": false` | 0.03 s | read back |

On a million documents with 100,000 different values, a `term` query takes 3.8 ms with `"index": false` and 0.8 ms
without. This holds for indices created from 14.4.0 on, and in a cluster once every node runs 14.6 or
later.

With both `index` and `doc_values` off, a field is only kept: a search on it answers `Cannot search on field [f] since it
is both not indexed, and does not have doc_values enabled.` `index` and `doc_values` are fixed once the field is mapped.

**Upgrading:** an index created by an older release keeps every value searchable, whatever these parameters say. New
indices follow them, and so do the ones you reindex or restore from a snapshot. To apply them to an existing index,
create a new one with the same mappings and copy the documents with `_reindex`. To keep long strings searchable in a new
index, give the field a higher `ignore_above`, or map it without one.

## Fields that answers leave out

A document with a vector of 768 numbers is about 8 KB of JSON, and a page of ten hits carries 80 KB that nobody reads. Leave
the field out of `_source` in the mapping (23.10.0):

```bash
curl -X PUT 'localhost:9200/articles' -H 'content-type: application/json' -d '{
  "settings": { "index.knn": true },
  "mappings": {
    "_source": { "excludes": ["embedding", "internal.*"] },
    "properties": {
      "title": { "type": "text" },
      "embedding": { "type": "knn_vector", "dimension": 768 }
    }
  }
}'
```

| In `_source` | Requests see |
|---|---|
| `"excludes": ["embedding", "internal.*"]` | everything else |
| `"includes": ["title", "author.*"]` | only these |
| `"enabled": false` | no `_source` at all |

Searches find documents by the fields left out, sort by them and count them, and `docvalue_fields` shows their values. To mark
words in such a field with [`highlight`](../highlighting/), give it `"store": true`.

- **An update loses them.** `_update` starts from what it sees and writes the document without the rest, as in OpenSearch. So does
  `_reindex`. Send whole documents to such an index. With `"enabled": false`, `_update`, `_update_by_query` and `_reindex` are a `400`.
- **It saves no disk.** Edgewit keeps the whole document in the shard, because replicas, `_shrink` and `nested` queries read it.
- **It hides nothing from anyone.** Use [field-level security](../users-and-roles/) for that.
- **It is fixed** once the index has one. An index without one can get one later.

## Stored fields

An application written for a field with `"store": true` reads it from `fields`, not from `_source`. That works since 24.0.0:

```bash
curl 'localhost:9200/articles/_search' -H 'content-type: application/json' -d '{
  "stored_fields": ["title", "tags*"],
  "query": { "match": { "title": "sensor" } }
}'
```

```json
{ "_index": "articles", "_id": "1", "_score": 0.29,
  "fields": { "title": ["A sensor in the cellar"], "tags": ["iot", "home"] } }
```

- **`_source` is left out** unless the request asks for it too. `"stored_fields": "_none_"` leaves out `_id` as well.
- **A document read by its id** has them with `?stored_fields=title,tags`, also in `_mget` and `_explain`.
- **It takes no disk.** Edgewit reads the value from the document it keeps, so in new mappings you can leave `store` out and
  ask for [`fields`](../formats-in-hits/) or `_source`.

## One bad value

A sensor that sends `"n/a"` for a temperature loses the whole reading: the value does not fit a `float`, and the document
is refused. With `ignore_malformed`, the value is skipped and the rest is indexed (8.0.0):

```json
PUT /readings
{ "mappings": { "properties": {
  "room": { "type": "keyword" },
  "celsius": { "type": "float", "ignore_malformed": true } } } }

PUT /readings/_doc/1?refresh=true
{ "room": "attic", "celsius": "n/a" }

GET /readings/_search
{ "query": { "term": { "room": "attic" } } }
```

The hit says which fields lost a value, and `_source` still has it:

```json
{ "_index": "readings", "_id": "1", "_score": 1.0, "_ignored": ["celsius"],
  "_source": { "room": "attic", "celsius": "n/a" } }
```

To find every such document, search for `{"exists": {"field": "_ignored"}}`, or for one field with
`{"term": {"_ignored": "celsius"}}`.

| Where | What it covers |
|---|---|
| `"ignore_malformed": true` on a number, `date`, `ip` or `geo_point` field | that field; it can be changed later |
| `"index.mapping.ignore_malformed": true` in the settings | every field that does not say otherwise; it can be changed while the index is closed |

- In a list, the values that fit are indexed: `[20.5, "n/a"]` is found by `20.5`. A `geo_point` with one bad point has none.
- Without it, the document is refused, and `caused_by` says why (12.0.0): `Value [300] is out of range for a byte`.
- `_ignored` names numbers, dates, addresses and points. An object where a value belongs is skipped without a word, as in
  OpenSearch, and so is what a `keyword`, `text` or `boolean` skips under the setting.
- A value where an object belongs, such as `"user": "kirk"` when `user` has fields of its own, is still refused, unless the
  index ignores conflicts (below).

In a cluster, upgrade every node before you use it.

### Conflicts with the mapping

Two services write to one index. One logs `"user": {"name": "kirk"}`, the other `"user": "spock"`. The first document
makes `user` an object, and OpenSearch refuses every document of the second. Edgewit can keep them (8.0.0):

```json
PUT /logs
{ "settings": { "index.mapping.ignore_conflicts": true } }

PUT /logs/_doc/1
{ "message": "signed in", "user": { "name": "kirk" } }

PUT /logs/_doc/2?refresh=true
{ "message": "signed out", "user": "spock" }

GET /logs/_search
{ "query": { "term": { "_ignored": "user" } } }
```

Document 2 is found by its `message`, not by its `user`; `_ignored` says `["user"]`, and `_source` has all of it.

| | `ignore_malformed` | `ignore_conflicts` |
|---|---|---|
| Skips | a value that does not fit a number, `date`, `ip` or `geo_point` | that, and a value for an object or an object for a value |
| Of a list | the values that do not fit | the whole field |
| Given | per field or for the index | for the index |
| In OpenSearch | yes | no ([proposed](https://github.com/opensearch-project/OpenSearch/issues/23745)) |

With both, a field that skips malformed values keeps the rest of its list. A metadata name such as `_id`, a mapping limit and
`dynamic: strict` still refuse the document. The setting can be changed while the index is closed.

## Lists of objects

Values of an `object` field are the document's own, so a search cannot tell which of them were together. Map a list whose
objects matter one by one as `nested`, and search it with a `nested` query (5.0.0):

```json
PUT /orders
{ "mappings": { "properties": { "items": { "type": "nested", "properties": {
  "color": { "type": "keyword" }, "price": { "type": "long" } } } } } }

GET /orders/_search
{ "query": { "nested": {
  "path": "items",
  "query": { "bool": { "must": [ { "term": { "items.color": "red" } }, { "range": { "items.price": { "lt": 20 } } } ] } },
  "inner_hits": {} } } }
```

This finds orders with one red item under 20, not those with a red item for 50 and a blue one for 10. `inner_hits` shows
which items they were, and `score_mode` how their scores make the order's (`avg`, `sum`, `min`, `max` or `none`). With `"explain": true` in it, `inner_hits` also shows how each item got its score, and with
`"version": true` the version of its order (37.5.0).

On 200,000 orders of five items each, a query for red items under 20 finds 23,483 orders in 44 ms. To be that fast, a query

- is made of `term`, `terms`, `range`, `exists`, `match_all`, `bool`, `constant_score` and `dis_max`, on text, `keyword`, `ip`,
  `date`, `boolean` and number fields;
- may have `prefix`, `wildcard`, `regexp` and `fuzzy` on `keyword` fields and on text (19.16.0);
- may write these as `match`, `match_phrase`, `multi_match`, `query_string` or `simple_query_string` (19.16.0);
- may change scores with `function_score` or `boosting` (19.16.0), but not with a `min_score`;
- may ask for objects in the items with a `nested` query inside, for orders written since 19.17.0;
- meets orders of 64 items or fewer, written since 19.15.0.

In older orders, each item must have exactly one value of the field, or all none, and the first query after a restart takes
a second to find out. `POST /orders/_update_by_query` writes them again.

Text is as quick to find with `match`, `match_phrase` and `term`, however many texts an item has (19.13.0). On 200,000 orders of
up to nine items, a word in an item with a `range` beside it finds 66,916 orders in 0.1 seconds, where 19.11 took 4.8. That
holds for orders written since 19.13.0.

Items are scored as OpenSearch scores them, by how many items have a word (19.14.0). On a shard of more than 10,000 orders, this
needs all of them written since 19.13; else a word counts once for each order.

For other queries and orders, Edgewit reads the items from `_source`. A `filter` beside the `nested` query leaves fewer
orders to read.

To count objects instead of documents, aggregate inside a `nested` aggregation, and go back to the orders with
`reverse_nested` (5.0.0):

```json
GET /orders/_search
{ "size": 0, "aggs": { "items": { "nested": { "path": "items" }, "aggs": {
  "colors": { "terms": { "field": "items.color" }, "aggs": {
    "price": { "avg": { "field": "items.price" } },
    "orders": { "reverse_nested": {} } } } } } } }
```

Each color shows how many items have it, their average price, and in how many orders they are.

On a million items of 200,000 orders, colors with an average price take 21 ms (19.15.0), where 19.13 took 4.1 seconds. That
holds for orders written since 19.15.0; `POST /orders/_update_by_query` writes the older ones again. A `filter`
inside may ask for words of a text and for objects in the items (19.18.0); if it does, orders of more than 64 items are read from
`_source`. On a million items, a `match` in a `filter` with an average price takes 118 ms.

### The best items of a bucket

`top_hits` inside shows items instead of orders (23.8.0). Here, the cheapest of each color:

```json
GET /orders/_search
{ "size": 0, "aggs": { "items": { "nested": { "path": "items" }, "aggs": {
  "colors": { "terms": { "field": "items.color" }, "aggs": {
    "cheapest": { "top_hits": { "size": 1, "sort": [ { "items.price": "asc" } ] } } } } } } } }
```

```json
{ "_index": "orders", "_id": "7", "_nested": { "field": "items", "offset": 1 },
  "_score": null, "_source": { "color": "red", "price": 9 }, "sort": [ 9 ] }
```

`_id` is the order, and `offset` the place of the item in it, from 0. Under `reverse_nested`, the hits are orders again.

### Lists in lists

Items can have lists of their own. Map `items.parts` as `nested` too, and go from one to the other in a query or an
aggregation:

```json
GET /orders/_search
{ "query": { "nested": { "path": "items", "query": { "bool": { "must": [
    { "term": { "items.color": "red" } },
    { "nested": { "path": "items.parts", "query": { "term": { "items.parts.material": "oak" } } } } ] } } } },
  "aggs": { "items": { "nested": { "path": "items" }, "aggs": {
    "colors": { "terms": { "field": "items.color" }, "aggs": {
      "parts": { "nested": { "path": "items.parts" }, "aggs": {
        "weight": { "avg": { "field": "items.parts.weight" } } } } } } } } } }
```

This finds orders with a red item that has an oak part, and gives the average weight of the parts of each color. On 625,018
parts in 249,924 items, such a query takes 13 to 67 ms and such an aggregation 20 to 40, where 19.16 took 0.4 to 6.5
seconds (19.17.0). Orders written before that need `POST /orders/_update_by_query`.

Objects that change on their own, such as the offers of a product, are better off as
[documents with a parent](../parents-and-children/).

### Fields of objects outside of `nested`

`items.color` belongs to the items, not to the order. Outside of `nested`, a query, a sort or an aggregation finds no value there (15.0.0). When
some searches care which values belong together and others do not, give the order a copy with `include_in_root`:

```json
PUT /orders
{ "mappings": { "properties": { "items": { "type": "nested", "include_in_root": true, "properties": {
  "color": { "type": "keyword" }, "price": { "type": "long" } } } } } }

GET /orders/_search
{ "query": { "term": { "items.color": "red" } },
  "aggs": { "colors": { "terms": { "field": "items.color" } } } }
```

The query finds the orders with a red item, the aggregation counts orders by color, and `nested` still tells the items apart.
`include_in_parent` does the same for lists in lists: it gives the values to the object around, or to the document when there is none.
The copy takes no room on disk. Neither parameter can be changed later.

**Upgrading:** before 5.0.0 the conditions could hold on different objects of a document, so a search may now find fewer
documents. Before 15.0 a search without `nested` saw the fields of the objects: [Upgrading to 15.0](../../project/upgrading-to-15/). Neither
needs a reindex.

## Look up one field

`GET /{index}/_mapping/field/{fields}` shows the mapping of the fields you name, by full name or pattern (12.0.0):

```json
GET /logs-*/_mapping/field/message,host.*

{ "logs-1": { "mappings": {
  "message": { "full_name": "message", "mapping": { "message": { "type": "text" } } },
  "host.name": { "full_name": "host.name", "mapping": { "name": { "type": "keyword" } } } } } }
```

Use it to compare one field over many indices. An index that does not have the field answers `"mappings": {}`.
With
`?include_defaults=true` each field also shows the parameters it leaves at their defaults (19.1.0).

## Which fields do these indices have

`_field_caps` lists fields by name or pattern over many indices, with their types and whether they can be searched and
aggregated. With daily indices, an `index_filter` asks only those of the days you look at (22.11.0):

```sh
curl -X POST 'localhost:9200/logs-*/_field_caps?fields=*' -H 'Content-Type: application/json' -d '{
  "index_filter": {"range": {"@timestamp": {"gte": "now-1d"}}}
}'
```

The answer's `indices` leaves out those whose dates all lie before yesterday. The filter does not look for documents
otherwise: an index stays unless its mapping, its name or its dates rule out a match. `{"term": {"status": 500}}` leaves
out the indices without a field `status`, not those without a 500.

## How large mappings may grow

A client that puts values into field names (`{"user_4711": true}`) would add fields forever, and every field costs
memory. As in OpenSearch, each index has limits (3.52.0), checked when its mappings change:

| Setting | Default | What it limits |
|---|---|---|
| `index.mapping.total_fields.limit` | 1000 | fields, with objects and multi-fields counted (a string mapped dynamically is two: the text and its `keyword`) |
| `index.mapping.depth.limit` | 20 | levels of objects, in the mappings and in a document |
| `index.mapping.nested_fields.limit` | 50 | `nested` fields |
| `index.mapping.nested_objects.limit` | 10000 | objects in the `nested` fields of one document |
| `index.mapping.field_name_length.limit` | 50000 | characters in one field's name |

A document that would pass a limit is refused with a 400 such as `Limit of total fields [1000] has been exceeded`, and
adds nothing. In a `_bulk` only that item fails. Use `dynamic: false`, `strict` or a dynamic template to keep unplanned
fields out, or raise the limit of an index that needs more:

```json
PUT /logs/_settings
{ "index.mapping.total_fields.limit": 2000 }
```

**Upgrading:** an index from an older release that is already over a limit keeps working: it opens, searches and takes
documents. It refuses only new fields, until you raise its limit. A stored index template over a limit refuses to make
new indices until its `settings` raise the limit.
