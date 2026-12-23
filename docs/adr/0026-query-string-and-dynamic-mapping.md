# 0026. `query_string` and `dynamic: true`

Status: accepted. Spec §4 (`dynamic: true`), §5 (`query_string`, the `q` URL parameter). Builds on ADRs 0005, 0011
and 0022.

## Context

Two backlog items kept common OpenSearch clients from working unchanged. Dashboards, log tools and people at a shell
search with `?q=status:500` or a `query_string` query, and Edgewit had neither (milestone M10). And many tools index
documents into an index they never mapped, relying on OpenSearch's default `dynamic: true`; Edgewit refused
`dynamic: true` outright (spec Q11), so those tools needed a mapping written by hand first.

## Decision

- **`query_string` parses into queries Edgewit already runs.** `search::query_string::syntax` is a hand-written
  parser for Lucene's classic syntax (terms, phrases with slop, field scopes, groups, ranges and `>`/`<` forms,
  `_exists_`, wildcards, boosts, `+`/`-`/`AND`/`OR`/`NOT`). Per shard, `query_string::expand` turns the parsed tree
  into `bool`, `match`, `multi_match`, `range`, `exists`, `wildcard` and `match_all`, as Lucene's parser builds
  `BooleanQuery`s from the same pieces, so scoring, analyzers and field patterns (`multi_match::expand`) are shared.
  Regular expressions and fuzzy terms need automata Edgewit does not have, so they are refused with a 400.
- **`q` is a body rewrite.** `_search` and `_count` turn `q` (with `df`, `default_operator`, `analyzer`, `lenient`)
  into `{"query": {"query_string": ...}}` in the request body before anything else reads it, replacing the body's
  query as OpenSearch does. A cluster forwards that body unchanged, so nothing else needs to know about `q`.
- **`dynamic: true` maps before it writes.** `Mappings::dynamic_fields` walks a document and returns the fields it
  adds, typed as OpenSearch's default dynamic mapping types them. Every write path (`_doc`, `_create`, `_update`,
  `_bulk`, and `_reindex` through `_bulk`) calls `Engine::map_dynamic` first: on one node it merges the fields into
  the catalog (`Mappings::merge`, as `PUT _mapping` does); in a cluster it sends them to the manager as a
  `PUT /{index}/_mapping` through `Peers::put_mapping`, which answers once every node applied the change. The write
  then runs with the new mappings, so the primary and its replicas index the fields alike. Fields live in tantivy's
  JSON fields (ADR 0008), so adding one needs no schema change.
- **`strict` stays the default.** A changed default would make every existing index accept typos silently; `true`
  is opt-in per index, as it is in an index template.

## Consequences

- The first document with a new field costs one catalog commit (one Raft round in a cluster) before it is written;
  later documents with the same fields cost nothing. Two writes that map the same new field with different types
  race: the second gets OpenSearch's `illegal_argument_exception` from the merge, or `mapper_parsing_exception` once
  the first is mapped.
- A dynamic `text` field's `keyword` subfield has no `ignore_above: 256`, because Edgewit's `keyword` has no
  parameters; `GET _mapping` shows that difference, and long strings are indexed whole.
- No `numeric_detection`, `date_detection: false`, custom `dynamic_date_formats`, dynamic templates, or `dynamic` on
  an object: each needs mapping parameters Edgewit does not have yet.
- `query_string` scores can differ from OpenSearch where Lucene rewrites more (for example a multi-field term with
  `default_operator: AND`); the compat tests compare matching documents, not scores.

## Amendment: leniency and several fields (3.46.0)

- **Lenient over every field.** OpenSearch builds the parser lenient when `lenient` is not given and the default fields
  are `*` (`QueryStringQueryBuilder.doToQuery`), and the parser's flag holds for every clause, those that name a field
  included. So `n:abc` on a number matches nothing by default, and is a 400 with `lenient: false` or with fields listed.
  A pattern reaches every field its name matches; the ones that are neither `keyword` nor `text` are left out only when
  the query is lenient.
- **The best field scores.** Patterns, regular expressions and ranges on several fields are a `dis_max` with
  `tie_breaker` and the fields' boosts, as words and fuzzy terms already were, instead of a `bool` that summed them.
  `simple_query_string` sums, because OpenSearch gives its parser `most_fields` and a tie breaker of 1.

## Amendment: neighbouring words are one text (5.2.0)

- **A run of words is parsed as one clause.** Lucene's parser reads two or more words with nothing between them as one
  text (its `MultiTerm` rule) and gives it to each field. A word is left out of the run when `:`, `^`, `~`, `*`, `AND` or
  `OR` follows it. Edgewit made a clause of each word, so `k:(new york)` found the `keyword` values `new` and `york`
  instead of `new york`, and with `default_operator: AND` two fields could hold one word each.
- **On one `text` field each word stays a clause,** which `minimum_should_match` counts. Elsewhere the run is one
  clause.
- `simple_query_string` keeps a clause per word, as OpenSearch's parser for it does.
- 42 queries of every shape gave OpenSearch 3.10.1's hits and scores.

## Amendment: `simple_query_string` has its own parser (7.0.0)

- **The rewrite into Lucene's syntax could not say what the simple syntax says.** The simple syntax has no precedence:
  `a | b + c` is `(a | b) + c`. A `-` negates one clause and joins it as any other, so `new -york` finds the documents
  with `new` and those without `york`. A `"` or `(` that nothing closes is ignored. `search::simple_query_string::syntax`
  reads the text as Lucene's `SimpleQueryParser` does, into the same tree of clauses that `query_string` has, so both
  still expand and run alike.
- **`flags`** is the set of operators the parser looks for; the rest is text.
- **Clauses nest at most 1000 deep,** counted over groups and changes of operator alike. OpenSearch counts only
  parentheses: 1,000 alternating `+` and `|` overflow its stack and end its process.
- **`type` in `query_string`** takes the types `multi_match` has. `phrase` gives a run of words to each field as a phrase.
- **`terms` and `range` on `text`** compare the indexed words. A range walks the field's sorted terms from its lower bound
  to its upper one, as `prefix` does.
- **`>` and `<` are read as OpenSearch reads them:** not by the parser, but from the text looked for in a field. So
  `n:(>5 AND <9)` works, `t:(>a b)` has the bound `a b`, `n:>5^2` has a boost, and `>5` with `fields` is a word.
  Edgewit's parser still takes a quoted bound, a time and date math after `field:>`, because its earlier versions did
  and OpenSearch has no better answer to them.
- **The query's `analyzer` also gives the letters** of patterns, fuzzy terms and bounds, and `whitespace` and `keyword`
  keep capitals. 792 queries over nine analyzers gave OpenSearch's hits, scores and highlights.
- 309 of 361 queries of every shape gave OpenSearch 3.10.1's hits and scores. 51 of the others have a `type` that
  Edgewit refuses, and one has a `time_zone` in a `range`, which Edgewit does not take.

## `time_zone`

- **One reader for every date bound.** `date_math::resolve` takes the zone, so `range`, `query_string` and `date_range`
  read dates alike. A date without an offset is a local time, and so are epoch milliseconds: OpenSearch reads the text
  first and then puts the zone on what it read. `+1d` and `/d` work on local days, `+1h` on the clock.
- **A time that clocks skip moves on by what they skip,** and of a time that they repeat the one whose offset is 0
  counts, or else the first: `java.time` does so. A `date_histogram` rounds by its own rule (`Zone::to_utc`).
- **`2026-03` ends with March 1st.** OpenSearch fills a missing month and day with 1 at both ends and only the time of
  day with its last value. Edgewit used the last day of the month or year.
- **`query_string` turns a word on one date field into a range** when it has a `time_zone`, but not a word on `fields`.
- 367 of 379 queries with a `time_zone` gave OpenSearch 3.10.1's hits. The other 12 name no zone or one Java refuses.
