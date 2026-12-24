# 0164. Other spellings of a text: the term and phrase suggesters

Status: accepted. Spec §5 (search body). Builds on ADRs 0040, 0045 and 0158.

## Context

"Did you mean" needs words that the index has and the user did not quite type. OpenSearch has three suggesters for it:
`term` corrects each word, `phrase` corrects a text as a whole, and `completion` finishes a text from a field of its
own type. Edgewit refused all of them.

## Decision

- **`term` and `phrase` come first.** They read the words that every `text` and `keyword` field has already.
  `completion` needs a field type and is refused until it has one.
- **The rules are Lucene's and OpenSearch's, step by step:** `DirectSpellChecker` finds the words near a word,
  `DirectCandidateGenerator` the candidates for each place in a text, and `WordScorer` with its three smoothing models
  says how likely they are after each other. The scores decide which texts are shown, so a formula of our own would show
  others. In 9,800 random requests every score was the same to the last digit shown.
- **Near words come from the automaton of `fuzzy` queries,** which walks the term dictionary once.
- **The search for texts keeps its place in a list,** not on the stack, so a large `token_limit` cannot overflow it.
  It stops at the search's `timeout`.
- **A shard sends its suggestions behind its aggregation states.** The message between nodes keeps its shape.
- **A search with `suggest` and neither `query` nor `aggs` has no hits,** as in OpenSearch.
- **`suggest` is refused for a user whose roles hide documents** (`dls`), with a 403. The words come from the term
  dictionary, which has those of hidden documents too. A masked field is refused as in ADR 0040, and a field hidden by
  `fls` is one that is not mapped.

## Consequences

- In a rolling upgrade, a node of an earlier release answers `suggest` with a 400.
- Divergences:
  - `collate` is refused: its query is a search template, which Edgewit does not have yet. (It has since, and `collate` too: ADR 0230.)
  - `max_inspections: 0` finds nothing; OpenSearch answers 500.
  - Two texts whose scores are the same but for the last bits may change places (21 of 9,800 random requests).
  - A boolean where a number belongs, or a number out of range, is a 400 with another type and reason.
  - The error for an analyzer or a field that the index does not have names its cause once; OpenSearch wraps it twice.
