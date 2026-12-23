# 0201. More stemmers, compound words and character pairs

Status: accepted. Spec §4 (custom analyzers). Continues ADRs 0140 and 0147.

## Context

OpenSearch's `stemmer` filter knows more languages than the language analyzers use: `light_finnish`, `minimal_english`, `kstem` and
others. Edgewit refused them by name, with the filters `kstem`, `dutch_stem`, `french_stem`, `german_stem` and `russian_stem`,
the `dictionary_decompounder`, and both settings of `cjk_bigram`.

## Decision

- **Every language of `stemmer` is there**, under each name that OpenSearch takes, in any case of letters where it does.
- **The new stemmers are Lucene's rules, rewritten.** Rules and word lists stay data: `kstem.txt` (the Krovetz stemmer's
  dictionary) and `portuguese.txt`. Each carries its licence: BSD for Jacques Savoy's light and minimal stemmers, the licence of
  the University of Massachusetts for `kstem` in `LICENSE-KSTEM`, Apache 2.0 for the rest.
- **A letter is what Java calls one.** In Java the vowel signs of Indic scripts are no letters, so rules that join two equal
  letters leave them alone. The French and Brazilian analyzers now do too.
- **`dictionary_decompounder` puts the parts at the place of the whole word.** A search for `schiff` finds `Dampfschiff`. A search
  for `Dampfschiff` through the same analyzer finds any of its parts, with `operator: and` too, as in OpenSearch. So the guide
  gives the filter to the index and not to the queries.
- **`cjk_bigram` with `output_unigrams` makes a graph**: a pair spans the positions of its two characters. Queries read it as ADR
  0147 reads synonyms.
- **`_analyze` finds the UTF-16 offsets of all tokens in one pass.** It counted from the start of the text for each token, so
  4,000 words took 1.57 s in a debug build; now 0.03 s.
- **Both filters count against the 256 MB** of ADR 0140, and `dictionary_decompounder` tries only the lengths that a word of its
  list has.

## The comparison

CI compares over 2,500 words of the new stemmers and 42 definitions of the two filters with OpenSearch 3.10.1. Before the merge,
2,680,000 words went through every stemmer on both servers, half of them generated from the rules' own endings, and the two filters
analyzed 12,000 random texts and answered 3,600 random searches: the same tokens, hits and scores.

## Consequences

- Upgrade every node of a cluster before you create an index with one of these filters.
- An index with the `french` or `brazilian` analyzer that holds words in Indic scripts finds those that end in a doubled vowel sign
  only after a reindex.
- **Documented divergences:**
  - `highlight` can mark a pair and its characters as one piece where OpenSearch marks two, or the other way round: 5 of 3,600
    searches.
  - `word_list_path` is refused, as every file on the server is.
  - The `standard` tokenizer gives a combining sound mark (`゙`) after a Chinese or Japanese character a token of its own, where
    OpenSearch keeps it with the character. Text in the usual composed form has none.
  - Not there: `condition`, `predicate_token_filter`, `min_hash`, `delimited_payload`, `delimited_term_freq`, `type_as_payload`,
    `concatenate_graph`, `hyphenation_decompounder` and `hunspell`.
