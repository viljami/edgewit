# 0271. Each way through a text as one token

Status: accepted. Spec §4.

## Context

`concatenate_graph` makes one token of a whole text, and one more for each other way through it: with the synonyms `mr` and `mister`, `mr bean` is `mister bean` and `mr bean`. A `keyword` holds a text whole too, but knows no synonyms. It was the last token filter of OpenSearch that Edgewit refused and that needs no scripts.

## Decision

- **A port of Lucene 10.6's `ConcatenateGraphFilter`**, with the parts of `TokenStreamToAutomaton` and `Operations.determinize` that it needs. The texts come in Lucene's order, because `max_graph_expansions` keeps the first ones.
- **The effort is counted as Lucene counts it.** A text that takes more than ten times `max_graph_expansions` is refused with the same `too_complex_to_determinize_exception`, down to the number of states in its reason. ADR 0270 gave filters a way to refuse a text.
- **The states take from the budget of the text** (`analysis/budget.rs`), 128 bytes each. A text of 1 MB, or a limit of 2,147,483,647 on many synonyms, ends in a 400 and not in a full memory.
- **Ways that end nowhere are left out first.** An empty word cuts a text in two, and Lucene still tries every way up to it.

## How it was compared

OpenSearch 3.10.1 gave the same tokens, order and errors for 1,500 requests made at random: up to two other filters before it, among them synonyms, n-grams, shingles and stop words, and any of its settings. 80 of the answers are unit tests.

## Where Edgewit differs

- A `token_separator` beyond ASCII is refused. OpenSearch writes a part of the character, so `a` and `b` joined with `ä` lose the `b`.
- A `multiplexer` with `concatenate_graph` in it is refused with the definition. OpenSearch takes the definition, and then fails on every text or answers with tokens at position -1.
