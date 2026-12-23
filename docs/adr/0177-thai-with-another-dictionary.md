# 0177. Thai with ICU's dictionary, and Lucene's word breaks for Armenian

Status: accepted. Spec §4 (field types), §5 M8, `_analyze`. Replaces the Thai part of ADR 0138, and settles issue 336, which
ADR 0119 left open.

## Context

Thai has no spaces between words. Lucene's `thai` tokenizer asks Java's `BreakIterator` for them, whose dictionary is under
the GPL, so Edgewit cannot have it. ADR 0138 therefore refused `thai`. The other choice today is `standard`, which makes
one token of each run between spaces: a search for `แมว` does not find `แมวนอน`.

ICU has a Thai dictionary of 26,383 words under the Unicode licence, which allows copies.

The `standard` tokenizer takes its word breaks from a newer Unicode than Lucene 10.6 does. The two differ for six
Armenian signs.

## Decision

- **`thai` uses ICU's word list**, which is in the repository with its licence (`tokenizer/thai/words.txt`). The crate
  `icu_segmenter` would bring 3 MB of data for all its languages; the list is 0.5 MB, and a trie of 132 KB once it is used.
- **It splits as Java does:** the longest word first, and a shorter one when what follows it is no word. This gave more of
  OpenSearch's words than ICU's own rules did.
- **Everything but the dictionary is Lucene's:** where numbers and words of other scripts end, the spelling of marks and
  vowels, `ๆ` for the word before it, the digits, and the 87 stop words. `_thai_` names those in any `stop` filter.
- **Each run is read a fixed number of times**, also one without spaces or known words. A text of only tone marks is put in
  order for 100 rounds at most.
- **`standard` splits at `֊`, `՚` and `՟`**, and `՛`, `՜` or `՞` alone is a token, as in OpenSearch.

## Measured

1,505 Thai texts, with 9,499 words in OpenSearch: 85.5% of these are words in Edgewit too, and 866 texts are the same from
start to end. Of 25 sentences of our own, 17 are. The rest differ where only one dictionary has a compound:
Edgewit keeps `ค้นหา` (search) whole, OpenSearch keeps `เครื่องบิน` (aeroplane).

## Consequences

- **Documented divergences:** a Thai text can split elsewhere, so a search can find other documents and score them apart.
  Text and query split alike in Edgewit, so what is in a text is found with the same words. A zero width space ends a word
  in the tokenizer, where OpenSearch keeps the run whole. OpenSearch reads 1,024 characters at a time and cuts the word at
  the end of each; Edgewit does not.
- No index changes for Thai, because the name was refused before. In a cluster, upgrade every node first.
- **Reindex fields with Armenian text that has these signs**, with `standard`, `armenian` or another analyzer on the `standard`
  tokenizer. Until then a search for a hyphenated word does not find it in the documents written before.
