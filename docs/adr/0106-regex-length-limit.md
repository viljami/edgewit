# 0106. A length limit for regular expressions

Status: accepted. Spec §3 (search), §4 (index settings).

## Context

A regular expression is compiled to an automaton before anything is searched, and that costs time and memory that grow
with its length. Edgewit took one of any length, so a single request could keep a node busy. OpenSearch refuses one
longer than `index.max_regex_length`, 1000 characters by default.

## Decision

- **`index.max_regex_length`** is an index setting, 1 to 2,147,483,647, 1000 by default. It can be given at creation or
  in a template, changed on an open index, and reset with `null`, as `index.max_terms_count` can.
- **It holds for the `regexp` query and for `/regular expressions/` in `query_string`,** in every request that takes a
  query. A longer one is OpenSearch's 400 `query_shard_exception` ("The length of regex [..] used in the .. has exceeded
  the allowed maximum of [..] ..").
- **The length is checked before anything reads the expression:** before the field is looked up and before its syntax,
  so an unmapped field, a wrong type or `lenient` do not let a long one through. Measured on OpenSearch 3.10.1, which
  counts as Java does: a character outside Unicode's basic plane, such as an emoji, is two.
- **`GET /{index}/_settings?include_defaults=true`** shows the limits an index was not given under `defaults`, so a
  client can read a limit before it runs into it.
- The two limits on a query live together in `settings::Limits`. They are stored under the names they had, so a
  catalog written by an older release reads as it did.

## Consequences

- A regular expression longer than 1000 characters, which Edgewit accepted before, is refused until the index's limit
  is raised. No stored data changes.
- **Documented divergences.** `defaults` holds only the settings Edgewit has, where OpenSearch lists every setting it
  knows. OpenSearch applies the limit to `include` and `exclude` of the `terms` aggregation too; Edgewit's `terms`
  has neither and refuses them.
