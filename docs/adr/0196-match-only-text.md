# 0196. `match_only_text` fields

Status: accepted. Spec §4 (mappings) and §3 (search).

## Context

`match_only_text` is OpenSearch's `text` for logs: a word scores 1, however often it occurs and however long the text is. OpenSearch
leaves frequencies, positions and norms out of the index, and reads `_source` to check a phrase.

## Decision

- **The type is a `text` field with a flag**, `TextField::match_only`. Analyzers, multi-fields, highlighting and `_analyze` are those of
  `text`.
- **Every word and phrase of it is a constant score** of its boost. `search::text::scored` is the one place that wraps them. `match` adds
  the scores of its words, and `cross_fields` does not blend such a field, as in OpenSearch.
- **Positions stay in the index.** A phrase needs no second read of the documents, and one that OpenSearch answers slowly costs what it
  costs on `text`. The price is that the type saves no disk here.
- **It takes `text`'s parameters except those that contradict it**: `norms: true`, `index_phrases: true`, `index_prefixes` and an
  `index_options` other than `docs` are OpenSearch's 400s. `text` and `match_only_text` do not change into each other.

## Checked

Every answer of the compat tests comes from OpenSearch 3.10.1: 24 queries on three fields, and the mappings, updates and
highlights.

## Consequences

- **Documented divergences:**
  - A fuzzy `match` scores as on `text`.
  - Phrases on a field with `index: false` are a 400, where OpenSearch finds nothing.
  - `_validate` and `_explain` show a phrase as `ConstantScore(…)`, not `SourceFieldMatchQuery(…)`.
  - The `unified` highlight of a `match_phrase_prefix` marks its last word too.
  - `fielddata`, `term_vector`, `similarity`, `eager_global_ordinals`, `boost` and `meta` are refused.
