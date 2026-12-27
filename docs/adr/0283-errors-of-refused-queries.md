# 0283. Errors of refused queries

Status: accepted. Spec §4. Extends ADR 0006, 0045 and 0261.

## Context

A refused query had OpenSearch's status and mostly its type and reason. It lacked the causes, and `_validate/query` showed the outermost error alone. Of 336 queries that OpenSearch 3.10.1 refuses, about 200 had an error that differed somewhere.

## Decision

- **An error keeps its cause.** `failed to create query: <why>` is made in one place (`search/uncreated.rs`) from the error that says why. An error of OpenSearch's own becomes the root cause of the search, as OpenSearch unwraps it. An error of Java's stays a `caused_by`.
- **`_validate/query` tells the whole chain** as Java's `getDetailedMessage` does, with the names of the classes: `QueryShardException[…]; nested: NumberFormatException[…];; java.lang.NumberFormatException: …` (`error/java.rs`). An error that is not the query parser's own is under `ParsingException[Failed to parse]`.
- **Texts change, answers do not.** A query that Edgewit answered is still answered, so this is a minor version. The queries that OpenSearch refuses and Edgewit answers are left for a major version.
- **Two refusals are gone,** which the comparison found: `geo_distance` takes `unit`, and a clause of a `bool` that is `null` is left out.

## How it was compared

520 queries on both servers, on 25 field types. OpenSearch refuses 453 of them. For 391 the answers of `_search` and `_validate/query` are the same to the letter. 385 of these are in one list (`search/tests/refused.json`), which Edgewit's own tests and the compat tests (`refused_queries.rs`) both read.

## Consequences

What still differs:

| Refused query | OpenSearch | Edgewit |
|---|---|---|
| a JSON number of more than 64 bits | shows its digits as bytes | shows it rounded |
| malformed JSON | the words of its JSON parser | its own words, with line and column |
| a `query_string` that does not parse | the tokens its parser expected, as `caused_by` | no `caused_by`, but for a leading wildcard |
| a `query_string` with an unknown `time_zone` | 500 | 400 |
| a negative `boost` | shows the query as JSON | names the query |
| a field of the wrong type for `geo_distance` or a decay | names a Java object, such as `NumberFieldType@7af4160b` | names the type |
| places without a latitude or longitude, or out of range, in `geo_distance` and `geo_bounding_box` | refused on the shard | refused when the query is read |
| a date with a single custom format | also gives the place in the text where Java stopped reading | leaves the place out |
| month 13 in a date with a custom format | 500 `date_time_exception` | 400 `parse_exception` |

Answered by Edgewit and refused by OpenSearch: `lenient`, `validation_method`, `distance_type`, `ignore_unmapped` and `max_determinized_states` with a value that is none; lists where one value is expected (`match`, `term`, `fuzzy`, inside `terms`); `null` in `terms`; an object in `ids`; `default_field` beside `fields`; a `distance` of 0 or less.
