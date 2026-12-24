# 0250 — Requests and values that OpenSearch refuses

**Status:** Accepted (2026-12-24)

## Context

Edgewit answered some requests that OpenSearch refuses. A typing error in `minimum_should_match` counted as 0, the last of two equal names
in a JSON object won without a word, and a number that no value of the field can equal found nothing. A client that is tested on
Edgewit then fails on OpenSearch, and a mistake stays hidden. Each refusal is a breaking change, so they ship together, in one major version.

## Decision

These are a 400, with OpenSearch's type and reason, except where another status is given:

- **`minimum_should_match`** that is no number, in every query. A condition that is not reached is not read, as in OpenSearch.
- **A name given twice in one JSON object**, in a search body and in a document.
- **`from` above 0 with `search_after`** (500, as in OpenSearch).
- **`collapse.inner_hits` without a `name`**, which had the name of the field.
- **`exists` with an empty `field`**, and a `boost` that is infinite or `NaN`.
- **A number that is out of range for the field** in a query: above 2⁶³-1 for a `long`, above 2³¹-1 for `integer`, `short` and `byte`.
- **A text with a letter or a blank for a `long`** (`"1d"`, `" 1"`), in queries and documents. The other number types read it, as in OpenSearch.
- **A `keyword` or `wildcard` value of more than 32,766 bytes** in a document, unless `ignore_above` leaves it out. Lucene keeps no longer one.

`query_string` also takes `escape: true`, which Edgewit accepted without effect.

- **Two readers for bodies.** `search::request::body` refuses equal names and reads what clients send. `body_from_node` lets the last one count
  and reads what another node sends on, because a node before 17.0 appends the URL's parameters to a body that may have them already. From
  17.0 on `timeout::with` blanks out the body's own field first. The blanks keep the line and column of errors.
- **Stored documents are read as before.** `document::stored` lets the last of two equal names count, so an older document can still be read and updated.
- **SQL and PPL compare each row** with a number that is out of range, so `WHERE n < 3000000000` on an `integer` still finds every row.
- **The place of an equal name** is a line and column (`at [1:31]`), as in all of Edgewit's JSON errors. OpenSearch gives a byte offset.

## Consequences

- Data on disk does not change, and no index needs a reindex. A reindex or a restore from `_source` refuses the documents that OpenSearch would refuse.
- Two differences are left for their own change: `composite.after` with a value of another type is accepted here, and a hexadecimal float
  such as `"0x1p3"` is refused here.
