# 0417: PPL's `patterns` and `graphlookup`

- Date: 2026-12-28
- Changes: [ADR 0416](0416-ppl-commands-that-make-rows-and-values.md)

## Context

`patterns` says what log lines have in common, and `graphlookup` follows documents that name one another. They were the last commands of OpenSearch 3.10.1's PPL
that Edgewit did not have, apart from those that start machine learning.

## Decision

- **`patterns` with `method=simple_pattern`** puts `<*>` for each run of letters and digits, or for what `pattern` finds. As it looks at one line at a time, a page
  of documents goes through it without the others in memory.
- **`method=brain` is OpenSearch's own algorithm**, step by step: numbers, addresses, times and ids are taken out by their form, then the words of a line that
  come equally often stand for what it has in common with others, and a more frequent or rarer word beside them becomes `<*>` where several stand in its place.
  The order of equally frequent patterns is that of Java's `HashMap`, so answers are equal to the last row.
- **Lines and patterns count towards `indices.breaker.request.limit`** (429). `buffer_limit` says how many lines are compared at a time.
- **`graphlookup` reads the other index once**, those documents that `filter` keeps, and makes the steps in memory. OpenSearch sends a search for each step of
  each row. The documents count towards the same limit, and the user needs the right to read the index.
- **A document is found once for each row**, at its first step. `maxDepth=0`, which is the default, makes the first step alone.

## Differences that stay

- Values are compared as they are stored. OpenSearch's search looks into the words of a `text` field without a `keyword` below it.
- Every document that a step finds is shown. OpenSearch stops at `index.max_result_window` for each step unless `usePIT=true`, which has no effect in Edgewit.
- `start` takes a list of values as well as one: `start=("Dev", "Dan")`. OpenSearch documents it, and its grammar refuses it.
- After `graphlookup … as r`, `expand r` gives a row for each document found, and `r.name` reads a field of it. OpenSearch finds no field `r` there.
- A missing field in `edge`, a `frequency_threshold_percentage` outside 0–1 and a field as the `start` of a query without rows are a 400 with the reason,
  a 500 in OpenSearch.
- Options of `patterns` may stand in any order and in capitals. OpenSearch wants the two thresholds last, and passes over names in capitals.
- `patterns … mode=aggregation` shows an empty line among the `sample_logs` of the empty pattern also where another line is missing.
- `batchMode=true as a` with the name of the `start` field gives the second column the name `a0`. OpenSearch mixes up the two.

## Consequences

- Of PPL's commands, those that start machine learning are left: `ml`, `kmeans` and `ad`.
