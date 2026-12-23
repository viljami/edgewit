# 0202. Clauses without words, and boosts below 0

Status: accepted. Spec §5 (`query_string`, `boost`, `geo_bounding_box`). Continues ADRs 0026 and 0035.

## Context

On a field with stop words, `fox AND the` found nothing: `the` became a query that matches no document, and the `AND` required it.
OpenSearch finds every `fox`. Edgewit also ran three requests that OpenSearch refuses: a `boost` below 0, which gave scores below 0,
and a `geo_bounding_box` that is flat or upside down.

## Decision

- **The parsers of both query strings ask whether an analyzer leaves words of a clause, and drop it if not.** They ask while
  parsing, as Lucene's do, because the order matters: in `"dog" "the" AND fox` the `AND` requires `dog`, the clause before
  the one that is gone. A clause stays when one of its fields keeps a word, or has no analyzer.
- **The analyzers of the default fields are collected once** for a query, each of them once, so a long text on many fields
  is not analyzed again for every field.
- **A `boost` below 0 is a 400** in every query and for every field with `^`, and so is a box without an inside. This breaks
  requests that ran before, so it is a new major version.

## Checked

35 queries with stop words, 14 with a `boost` below 0 and 4 boxes are compat tests on OpenSearch 3.10.1. 10,000 random query strings ran on
both servers, and 118 still differ in a score, a hit or an error, for the reasons below.

## Consequences

- **Documented divergences** in query strings: `*` as one clause of several, quoted phrases over several fields with `most_fields`
  and `bool_prefix`, `minimum_should_match` with a single required clause, and the query's `analyzer`, which cuts no text for
  a number field: with it OpenSearch finds the number 2 for `>2` (spec §5).
- The reason for a refused `boost` names the query, where OpenSearch writes the whole of it.
