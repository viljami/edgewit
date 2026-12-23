# 0206. The mapping of single fields, and mappings without hidden fields

Status: accepted. Spec §4 (mappings) and §6 (security). Continues ADR 0040.

## Context

OpenSearch shows the mapping of single fields with `GET [/{index}]/_mapping/field/{fields}`, and its action group `read` allows
it. Edgewit had no such endpoint. `GET /{index}` and `GET /{index}/_mapping` refused the index options that OpenSearch takes, and
showed a role with `fls` the names and types of the fields it hides, which OpenSearch leaves out.

## Decision

- **The answer is made from what `GET /{index}/_mapping` shows** (`mapping::by_field`), so the two cannot say different things.
- **One function reads the indices of all three endpoints** (`index_options::metadata`): it applies `ignore_unavailable`,
  `allow_no_indices` and `local`, and takes out the fields the user's roles hide, as `_field_caps` does.
- **`include_defaults=true` is refused by name.** OpenSearch then lists 8 parameters for a `long` alone, some of which Edgewit
  does not have. `false` is the default.

## Checked

8 compat tests on OpenSearch 3.10.1: every shape of field, names that are no field, patterns, and 12 forms of the index options on
each of the three endpoints. Edgewit's own tests read all three as a user whose role hides a field.

## Consequences

- A user with `fls` no longer sees hidden fields in mappings. A client that read them there needs a role that shows them.
- A role that masks fields (`masked_fields`) shows them in mappings, as in OpenSearch, but not their aliases (ADR 0182).
