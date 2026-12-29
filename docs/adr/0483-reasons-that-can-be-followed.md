# 0483: Reasons that can be followed

- Date: 2026-12-29
- Changes: [ADR 0006](0006-document-storage-wal-and-recovery.md), [ADR 0045](0045-validate-and-explain.md)

## Context

77 differences noted while building were measured again on OpenSearch 3.10.1. 66 were gone. Of the others, three left a user without an answer:

- A document with a comma too many was refused with `failed to parse` and nothing else. In a `_bulk` of thousands that tells neither
  what is wrong nor where. OpenSearch gives a `caused_by`.
- `_explain` showed the boost of a `bool` or a `dis_max` only in the sum. The clauses below it had scores without it, so 3.0 was "the sum of"
  0.5 and 0.5. Lucene hands the boost down to the clauses.
- A `geo_distance` whose centre is written as `"place.lat": 60, "place.lon": 24` was refused.

## Decision

- **A document that is no JSON object has a cause of OpenSearch's type:** `not_x_content_exception` when it does not begin with `{`,
  `illegal_argument_exception` for something after the object, `unexpected_end_of_input_exception` when it is cut, and else
  `json_parse_exception`. The texts of the first two are OpenSearch's. The others are those of our parser: `trailing comma at line 1
  column 8`. OpenSearch's name a byte and a switch of its Java library.
- **A boost is handed down in explanations.** Scores are computed as before; only the tree changes.

- **The centre of a `geo_distance` may be given in halves,** and a number is read as a geohash, as OpenSearch does.

## Not chosen

- The words of OpenSearch's JSON parser. There are some twenty, they change with the library, and a line and a column help more.

## Consequences

- **`ignore_above` is refused on a type other than `keyword` and `wildcard`,** as in OpenSearch. It had been taken and had changed nothing,
  so a mapping that worked here failed there. This is breaking and goes into 34.0 with the other changes of that version. An index that
  has it keeps it and works on, but its mapping cannot be sent again as it is shown.
