# 0415: PPL's functions of lists, JSON and text

- Date: 2026-12-28
- Changes: [ADR 0236](0236-sql-expressions.md), [ADR 0414](0414-ppl-charts-and-lists.md)

## Context

SQL and PPL shared one table of functions. OpenSearch 3.10.1 has 41 more in PPL only: 15 of lists, 11 of JSON texts, and digests, address ranges,
regular expressions, numbers as text and dates by the letters of C. Without them `mvexpand` had little to take apart.

## Decision

- **PPL has a table of its own, read before the shared one.** SQL refuses these names as before, as OpenSearch's SQL does.
- **A list knows the type of its values.** `mvindex(array(1, 2), 0)` is an `int`, `split(k, ',')` holds strings, and a list of several types has none.
- **`x -> x + 1` is an expression that reads a field named `x`.** `transform`, `filter`, `exists`, `forall` and `reduce` put each value in its place. Any
  other field of the row can be read too. `mvmap(l, l * 10)` is `transform(l, l -> l * 10)`.
- **`mvappend` takes every value of a field** that has several. Every other expression takes the first (ADR 0414).
- **JSON texts keep the order of their fields**, and `json_object` gives them in the order of a Java `HashMap`, as OpenSearch does. A text that is no JSON
  gives `null`.
- **`replace` reads its second argument as a regular expression in PPL**, as OpenSearch does. It read it as plain text: `replace('a.b', '.', '-')` was `a-b`
  and is `---`. This changes answers, and is part of 26.0.
- **What a function makes counts towards `indices.breaker.request.limit`** (429) from 64 KB on, and so do the values that `eval` gives. A few nested calls
  could make a text of any length before.

## Differences that stay

- OpenSearch answers a 500 where a condition in `filter`, `exists` or `forall` is more than one comparison, reads a field of the row or meets `null`, for
  `transform` with a place and a field, for `reduce` over an empty list, `mvjoin` of numbers, and `mvindex` with a `bigint`. Edgewit computes them. `null`
  does not meet a condition.
- `json_delete`, `json_set`, `json_append`, `json_extend` and `json_keys` of a text that is no JSON are a 500 in OpenSearch.
- `json_append` and `json_extend` to an object leave it as it is. OpenSearch adds a field `meaningless_key`.
- `json_set` of `a{}.b` adds `b` to an object of the list without one. OpenSearch adds `.b`.
- `json_object` and `json_array` hold an IP address as text. OpenSearch writes the properties of a Java object.
- `json_array_length` reads only JSON. OpenSearch also reads `[a, b]` and `[1,,2]`.
- The functions of JSONPath, such as `a.length()`, and its filters give `null`.
- `max` and `min` name one type for the column: `bigint` for an `int` and a `bigint`. OpenSearch names that of the first row. `typeof` of them is that type,
  `UNDEFINED` in OpenSearch.
- `mvappend(tags, 'z')` adds each tag. OpenSearch adds one text `[x, y]`.
- `isblank`, `isempty` and `tostring` take values of every type.
- `cidrmatch` with a range that has no `/` compares two addresses. OpenSearch answers a 500.
- Errors of wrong expressions and of regular expressions say more than OpenSearch's, or something else.

## Consequences

- `%A` and `%B` of `strftime` are short names (`Tue`, `Nov`), as in OpenSearch, whose plugin has no locale.
- Next: `convert` with its functions (`memk`, `dur2sec`, `ctime`, …), `patterns`, `spath`, `geoip`, `makeresults`, `foreach`, `xyseries`.
