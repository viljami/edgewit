# 0499: Scripts in the language `expression`

- Date: 2026-12-30
- Extends: [ADR 0486](0486-scripts-in-painless.md), [ADR 0488](0488-scripts-in-searches.md) and [ADR 0489](0489-scripts-in-aggregations.md), which left this language out
- Replaces: the last use of the small script language of [ADR 0148](0148-pipeline-aggregation-gaps.md)

## Context

OpenSearch takes Lucene's expressions wherever a script gives a number: filters, scores, script fields, sorts by number, `terms_set`, aggregations, `bucket_script` and `bucket_selector`. Edgewit had
them for `terms_set` and the two bucket aggregations only, in a language of its own that differed in the kinds of numbers, the functions and every error.

## Decision

- **A crate of its own, `edgewit-expression`,** reads and runs the language: `lexer`, `parser` with the precedence of Lucene's grammar, `compile` for functions and names, `run`. It knows nothing of
  indices. 215 formulas with what OpenSearch 3.10.1 answers, or where it says they are wrong, are its tests.
- **Numbers are cast as in the bytecode that Lucene makes:** `&` and `<<` take whole numbers, and `!`, `&&`, `||` and `?:` take an `int`, for which `0.5` is false.
- **A name stands for a number that is found once a shard:** a param by its whole text, `_score`, `_value`, or a member of `doc['field']`. The values come from the same columns as those of Painless,
  so nested objects, aliases and hidden fields and documents behave the same.
- **OpenSearch's oddities stay,** since clients see them: `_score` is 0 in a sort and in a filter, `doc['place'].empty` is 1 when there is a place, a document without a value has 0, and a script over the
  values of a field in an aggregation is reckoned once a document, with its first value.
- **The small language of ADR 0148 is gone.** `aggs/script` had 1,600 lines.

## Differences that stay

- `bucket_script` and `bucket_selector` name the Java class of the compiled script in two errors. OpenSearch adds the address of the object.
- An aggregation over texts says "Cannot use expression with text variable" without that object.
- `getYear()` and its siblings count in the Gregorian calendar before 1582 too. A moment more than 9999 years away gives 0.

## Consequences

- Scripts have no language left that OpenSearch has and Edgewit lacks.
- `a > 1` in a `bucket_selector` with a param or path that the script does not read is an error now, as in OpenSearch.
- An expression has no loops, so it needs no limits but the depth of 1024 that Lucene has.
- This refuses scripts that Edgewit took, so it comes in a major version.
