# 0294. Fragments of sentences

Status: accepted. Spec §5 (search). Replaces how ADR 0028 cuts fragments; follows ADR 0181 and 0237.

## Context

`highlight` marked OpenSearch's words but cut a text at word boundaries, showed fragments in the order of the text, and passed over most options: `type`, `order`, `no_match_size`, `highlight_query`, `matched_fields`, `boundary_scanner`, `tags_schema` and `fragmenter` were taken and did nothing. A search page moved from OpenSearch showed other excerpts.

OpenSearch's default highlighter, `unified`, finds sentences with Java's `BreakIterator`, and scores them with BM25 to choose the best.

## Decision

- **Sentences and words end where Java ends them.** The rules are written from what Java 25 answers: classes of characters and a table of states, found by asking it about texts, because Java's own tables are under the GPL. The classes come from ICU's properties, which Edgewit already ships (`icu_properties`), so the image does not grow by a dictionary. Of 60,000 random texts, one is cut elsewhere, at a danda. `breaks/java.json` keeps 250 of them as a test.
- **Two quirks of Java are kept,** because they move fragments: an iterator that is asked for a place begins to read at a safe place before it, and it remembers the last break it has found.
- **`unified` is OpenSearch's algorithm:** passages around the found words, as many whole sentences as fit `fragment_size` and a cut at a word in one that is longer, scores by how often a word is in the field and how early the passage comes, the best `number_of_fragments`, shown in the order of the text or by `order: score`.
- **`plain` is Lucene's older one:** each value by itself, a cut at the first word past each multiple of `fragment_size`, one point per different word. `fragmenter: simple` may cut inside a phrase, `span` does not.
- **Every option works or is refused** in OpenSearch's words, with the place in the request. This is breaking, so it is a major version.
- **`fvh`** needs a field with `term_vector: with_positions_offsets`, as in OpenSearch, and then cuts as `unified` does. A third algorithm for the same excerpts was not worth its code.

The list `opensearch.json` holds 336 searches with OpenSearch's answers. The unit test of the highlighter and the compat test read the same file. Another 2,400 random searches compared the two servers while this was built.

## Consequences

- A search page shows the excerpts it showed on OpenSearch.
- Fragments are longer than before where a sentence is, and begin with a sentence.
- **Documented divergences.**
  - `fvh` cuts as `unified` does; its `boundary_chars`, `boundary_max_scan`, `fragment_offset` and `phrase_limit` are read and change nothing.
  - `boundary_scanner_locale` changes nothing: sentences end by the rules for every language.
  - `plain` gives each found word one point; OpenSearch takes a `boost` and the distance of a `fuzzy` word into account, which can choose other fragments.
  - In OpenSearch, `plain` carries state from one value and one hit to the next: after a phrase at the end of a text, the next text may be shown whole, and a field that two entries of `fields` name keeps the first one's `fragmenter`, tags and query. Edgewit starts afresh.
  - A `max_analyzer_offset` that falls inside a surrogate pair leaves out the whole value in OpenSearch's `plain`.
