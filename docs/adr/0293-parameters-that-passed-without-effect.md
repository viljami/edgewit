# 0293. Parameters that passed without effect

Status: accepted. Spec §5 (search, multi-get). Follows ADR 0104 and 0284.

## Context

Comparing 170 request bodies with OpenSearch 3.10.1 found parameters that Edgewit took and passed over:

- `quote_field_suffix` in `query_string` and `simple_query_string`. OpenSearch searches a phrase in quotes in the field of that ending, such as `title.exact` for `title`, so that quotes ask for the exact words.
- a name that `_source` does not have, such as `{"_source": {"include_fields": ["a"]}}`, which showed the whole document;
- a name that the body of `_mget` does not have, and `docs` or `ids` that are no list.

## Decision

- **`quote_field_suffix`** works on phrases alone: every field that the phrase reaches, patterns expanded, is replaced by the one with the ending where the index has it. A field reached twice counts with both weights multiplied. A list of 69 queries holds both servers to the same documents and scores.
- **`_source` in a search** is read with OpenSearch's rules and refused in its words, with the place. **In `_mget`** it takes what OpenSearch takes there: numbers as names, `"true"` and `"false"` as booleans, `null` as everything, and `includes` beside `include` as one list.
- **The body of `_mget`** is a 400 for anything but lists of `docs` and `ids`. In a cluster, a body with both or with another name goes to the node's own handler, so its error is the same.

These refusals ship with those of ADR 0292 in one major version.

## Consequences

- A typing error in `_source` or `_mget` is named instead of showing more than was asked for.
- **Documented divergences.** OpenSearch answers an unknown name in the `_source` of an `_mget` document with a 500, Edgewit with a 400. An unknown name beside `_source` in such a document is a 400 in Edgewit whatever its value; OpenSearch passes over a list or `null` there.
