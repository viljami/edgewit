# 0140. Custom analyzers

Status: accepted. Spec §4 (field types), §5 M8, `_analyze`. Builds on ADRs 0011, 0044 and 0113.

## Context

An OpenSearch index names its own analyzers in `index.analysis`: char filters that change the text, one tokenizer that
splits it, and token filters that change, drop or add tokens. Edgewit refused them. They come in two parts, because
filters that add tokens (synonyms, n-grams, shingles) need queries that read several tokens at one position. This is the
first part: every component that gives at most one token for each.

## Decision

- **The definitions stay as they were sent.** The catalog keeps `index.analysis.*` as strings and lists of strings, as
  OpenSearch does, and `GET /{index}/_settings` shows them. The analyzers are built from them when the catalog is read,
  so what is on disk does not depend on how Edgewit runs them. Index templates merge the settings key by key.
- **Definitions are checked when the index is created**, in OpenSearch's order and with its words: some mistakes refuse the
  definition, others fail each analyzer that uses the component (`Failed to build analyzers: [a, b]`).
- **They change on a closed index only.** The documents that are there keep their old tokens, as in OpenSearch.
- **An index can name its own analyzer after a built-in one**, and `default` and `default_search` are the analyzers of fields
  that name none. `default_search` also goes before the `analyzer` of a field that has no `search_analyzer`, which is what
  OpenSearch does.
- **A token keeps its place in the text that was sent**, through every char filter, in UTF-16 units. Highlights mark that text.
- **Java's regular expressions are translated** to `fancy-regex`: ASCII classes, Java's line ends, flags inside the
  expression, replacement texts. `simple_pattern` runs on `regex-automata`, whose automaton finds the longest match as
  Lucene's does. Expressions without look-around or back references take linear time.
- **Patterns in `query_string` go through the components that only change letters**, as in OpenSearch: `Caf*` finds `cafe`
  where `asciifolding` is on, and no pattern is stemmed.
- **What Edgewit does not have is refused by name** when the index is created, and so are files on the server
  (`stopwords_path` and its like): no node reads word lists from its disk.
- **The stemmers are Lucene's.** The Snowball crate is newer than Lucene 10's code, so English, French, German, Spanish and
  Turkish have the older rules back.

## The comparison

Random definitions on random text ran on OpenSearch 3.10.1 and on Edgewit: 6,000 requests to `_analyze` and 130 indexes with
14 searches each. All 36 languages of the `stemmer` and `snowball` filters stemmed up to 28,089 words each. What still differs
is below. CI compares over 300 definitions, errors included, on both servers.

## Consequences

- **Reindex a field with `simple` or `stop` when its text has vowel signs** (as Hindi, Bengali and Thai do), or words of
  more than 255 letters. Lucene's letter tokenizer splits a word at a vowel sign and Edgewit did not, so a query for such a
  word finds documents written since only.
- Upgrade every node of a cluster before creating an index with an analyzer of its own.
- A term of more than 32,766 bytes, which only a tokenizer without a longest token makes, refuses the document, as in
  OpenSearch.
- **Documented divergences:**
  - `position_increment_gap` below 0 is refused; OpenSearch takes it and then refuses documents.
  - A replacement that names a group the expression does not have is refused with the definition; OpenSearch answers a 500
    when it analyzes. `Invalid escaped char`, `Invalid mapping rule` and `Invalid keyword override rule` are a 400, not a 500.
  - Half of a surrogate pair, as `truncate` or a one-character `ngram` leaves of an emoji, is `U+FFFD`.
  - One text may take 256 MB while it is analyzed (`analysis/budget.rs`). A replacement can make a text many times longer, and `edge_ngram` with a large `max_gram` keeps every start of it, so a small request could otherwise fill the memory of a node. The document or the `_analyze` request is refused with a 400. OpenSearch goes on until its heap is full.
  - The offset of a token that starts at a cut or after a `limit` can differ by a character that Lucene has not read yet.
  - Malformed HTML tags with an attribute right after another's quote end elsewhere.
  - `highlight` with `type: plain` marks as `unified`: overlapping n-grams are marked apart, not as one.
  - Not there: the tokenizers `classic`, `thai` and `uax_url_email`; the filters that add tokens; normalizers; the stemmers
    without an implementation here, such as `kstem`, `lovins` and `light_finnish`; the regular expression flags `CANON_EQ`
    and `UNICODE_CHARACTER_CLASS`.
