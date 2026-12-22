# 0079. Regular expressions

Status: accepted. Spec §5 (search). Builds on ADR 0011 (full text, `prefix` and `wildcard`) and ADR 0026
(`query_string`). First half of the fourth milestone of "mappings that tune themselves, and more of
`query_string`".

## Context

Edgewit refused the `regexp` query and `/regex/` in `query_string`. Kibana-style search bars, OpenSearch Dashboards
and log tools send both. OpenSearch reads them with Lucene's `RegExp`, which is not the syntax of Rust's `regex` or
`fancy-regex`: the expression always matches the whole term, `"..."` is a literal string, `@` is any string, `<n-m>`
a number in a range, `&` an intersection, `^` and `$` are ordinary characters, and the syntax is chosen by flags.
Translating to another engine would get these wrong at the edges, and its errors would not be Lucene's.

## Decision

- **Lucene's grammar, ported rule for rule** (`search/lucene_regex`): the same recursive descent, flags
  (`INTERSECTION`, `EMPTY`, `ANYSTRING`, `INTERVAL`, `COMPLEMENT`, `ALL`, `NONE`, and `flags_value`), predefined
  classes (`\d`, `\s`, `\w` and their capitals), case-insensitive characters but not ranges, and Lucene's messages
  with their positions ("expected ']' at position 2"). As in Lucene 10, `~` is a literal unless `COMPLEMENT` is
  asked for.
- **No automaton.** A term is matched by tracking the set of positions each part of the expression can end at,
  which handles intersection and complement directly and costs time linear in the term per node. Terms are short, and
  the term dictionary is scanned as `wildcard` scans it, through the keyword column when a pattern matches many.
- **The `regexp` query is a third kind of term pattern**, beside `prefix` and `wildcard`: the same fields, constant
  score, `boost`, `case_insensitive`, constant-score `rewrite` values and errors. `max_determinized_states` is read
  and changes nothing, since there is no automaton to bound.
- **`/regex/` in `query_string`** is read as Lucene's lexer reads it (anything up to an unescaped `/`, a `~` after it
  read and ignored, `^boost`), lowercased on `text` fields as the standard analyzer normalizes it, and run with
  `ALL`. Highlighting marks the terms it matches.
- **A `query_string` that does not parse** answers OpenSearch's "Failed to parse query [..]" without the parser's
  reason, which OpenSearch keeps in a `caused_by`; Edgewit's own refusals still add theirs.

## Consequences

- A `regexp` with a scoring `rewrite` stays refused, as for `prefix` and `wildcard`.
- Fuzzy terms (`term~2`) and the `fuzzy` query are the second half of the milestone.
- A pattern or regular expression on several fields at once (`query_string` without a field) summed the fields' constant
  scores, where OpenSearch takes the best; since 3.46.0 it takes the best too (ADR 0026, amendment).
