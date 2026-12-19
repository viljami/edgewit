# 0044. The analyze API

Status: accepted. Spec §5. Follows ADR 0011.

## Context

`_analyze` shows the tokens an analyzer makes of a text. People use it to debug why a `match` query does or does not
find a document, and Dashboards' and clients' consoles send it. Until 3.5 Edgewit answered it with a 404. Edgewit has
OpenSearch's built-in analyzers `standard`, `simple`, `whitespace`, `keyword` and `stop` (ADR 0011), but no custom
analyzers, so the answer can only be as rich as those.
<https://docs.opensearch.org/3.10/api-reference/analyze-apis/>

## Decision

Milestone 1 of the debugging APIs (3.5.0) delivers `GET|POST /_analyze` and `/{index}/_analyze`:

- **Analyzers:** the five built-ins by name, the index's `default` (`standard`), and a field's index analyzer with
  `field` (`text`: its `analyzer`; `keyword`: the whole value). A field of another type is refused as in OpenSearch.
- **Components:** `tokenizer` (`standard`, `whitespace`, `letter`, `lowercase`, `keyword`, by name or as an object
  with `type` and `max_token_length`) and `filter` (`lowercase`, `uppercase`, `stop` with `stopwords` and
  `ignore_case`). Filters without a tokenizer make OpenSearch's custom normalizer.
- **The answer** follows Lucene: offsets in UTF-16 code units, the standard tokenizer's types (`<ALPHANUM>`, `<NUM>`,
  `<EMOJI>`, `<IDEOGRAPHIC>`, `<HIRAGANA>`, `<KATAKANA>`, `<HANGUL>`, `<SOUTHEAST_ASIAN>`), `word` for the others,
  gaps left by stop words, and several texts numbered on, with the position gap OpenSearch uses (0 for a global
  named analyzer or a `keyword` field, 100 otherwise). `explain` shows each stage with `bytes`, `positionLength` and
  `termFrequency`, filtered by `attributes`.
- **Errors** as OpenSearch's: the body's `x_content_parse_exception` with `[line:col]`, the request validation, and
  "failed to find (global) analyzer/tokenizer/filter" for unknown names.
- **Permission:** `indices:admin/analyze`, on the index, or on `*` without one.

The analyzers were reorganized into a tokenizer and filters each, so `_analyze` and indexing share one code path, and
tokens now carry their offsets and types.

## Consequences

- **Not supported (400, "not supported by Edgewit"):** OpenSearch's other analyzers, tokenizers and filters (such as
  `english`, `ngram`, `asciifolding`), char filters, normalizers, `stopwords_path`, predefined stop word lists other
  than `_english_` and `_none_`, and a filter's `language`. Unknown names get OpenSearch's own error.
- Milestone 2 (3.6.0): `_validate/query` and `_explain`.
