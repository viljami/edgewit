# 0390: The field type `version`

- Date: 2026-12-27

## Context

OpenSearch 3.10 has a field type for version numbers, by which `2.10.0` comes after `2.9.1` and `1.0.0-rc.1` before `1.0.0`.
A `keyword` compares them letter by letter. Edgewit refused the type.

## Decision

- **A `version` is a `keyword` inside**, named by its options as `wildcard` is (ADR 0197). Its terms are the versions as they
  are written. Its column holds a text that sorts: each number with 20 digits, and `~` after a release, which comes after
  the `-` of a pre-release. No new place on disk is needed: the column lies where that of a `keyword` without an index does.
- **What reads which is as in OpenSearch 3.10.1.** `term`, `terms`, `prefix`, `wildcard`, `regexp`, `fuzzy` and the
  full-text queries look at the version as it is written, so `1.0.0+b1` is not `1.0.0`. `range`, sorts, aggregations and
  `docvalue_fields` read the sorting text, and show it.
- The input rules are OpenSearch's too: brackets count for nothing, spaces stand for dots, each number fits 32 bits, and
  anything else that is no semantic version is a 400.
- With `index: false`, patterns and `fuzzy` are refused, and `term` finds nothing, as it compares with the sorting text.
- **`exists` finds every document with a version**, whatever `index` and `doc_values` say. OpenSearch 3.10.1 finds none unless
  both are on.

## Consequences

- Numbers inside a pre-release compare as words, as in OpenSearch: `alpha.10` comes before `alpha.2`.
- Bucket keys and sort values are long texts such as `00000000000000000002.00000000000000000010.00000000000000000000~`.
  An application reads the version itself from `_source` or `fields`.
