# 0205. Refused documents say why, and points read as in OpenSearch

Status: accepted. Spec §4 (mappings) and §7 (errors). Continues ADRs 0035 and 0162.

## Context

OpenSearch adds a `caused_by` to the error for a document: a number that is out of range, a date in none of the field's formats.
Edgewit named the field and the value only. The comparison also showed four differences in what a `geo_point` field takes: a geohash
was the centre of its cell, `lat,lon,altitude` was refused, and capital letters in a geohash and a `null` in a list were taken.

## Decision

- **`document::cause` finds the words for a value that was refused.** Checking a document costs what it did: the cause is looked for
  after the refusal.
- **The place in the request is left out.** OpenSearch's JSON parser adds `at [Source: ...; byte offset: #13]`. Edgewit checks a
  document after it is read, and no longer knows the offset.
- **A geohash is the south-west corner of its cell**, in documents, queries, `missing` and contexts, as Lucene decodes one.
- **`ignore_z_value: true` is kept and `false` refused by name.** `true` is what Edgewit does.

## Checked

16 compat tests on OpenSearch 3.10.1 cover 13 types with 17 values each, and 40 forms of a point in 3 mappings.

## Consequences

- **Points written as a geohash move from the centre to the corner of their cell.** Documents that are there keep the centre until
  they are written again. A geohash of 12 letters moves by up to 2 cm, one of 5 by up to 3.5 km.
- **Breaking:** a geohash with capital letters and a `null` in a list of points are refused, as in OpenSearch.
- **Documented divergences:** no place in the request; a `binary` field gives no cause; a whole number above 2^64 is shown rounded;
  `NaN` as a coordinate, a list of one number, and a list in a point are refused in other words.
