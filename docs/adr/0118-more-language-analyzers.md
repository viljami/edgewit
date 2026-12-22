# 0118. Eight more language analyzers

Status: accepted. Spec §4 (field types), §5 M8, `_analyze`. Builds on ADR 0113.

## Context

ADR 0113 added `english` and `finnish` and left the other languages for later. A comparison of each language's words
with OpenSearch showed which of its analyzers use a Snowball stemmer, as Finnish does, and which use one of Lucene's
own. Those of the first kind need little more than their stop words and letters.

## Decision

- **`danish`, `dutch`, `hungarian`, `irish`, `norwegian`, `romanian`, `russian` and `turkish`,** each with Lucene's
  filters in Lucene's order. Lucene's own filters are written here: Irish prefixes (`d'`, `t-`, `nA`), Romanian letters
  with a cedilla, Turkish `I` and `ı`, `İ` and `i`, and what follows a Turkish apostrophe.
- **The stemmer is `waken_snowball` again.** It follows Snowball 3.0, which is newer than Lucene 10.6's code in one of
  these languages: Norwegian spares some words in `-ers` and takes `ê`, `ò`, `ó` and `ô` for vowels. Both are undone
  before the word reaches it, so the crate stays unchanged. For Dutch it has both the stemmer Lucene uses and its
  successor; Lucene's four words with a given stem (`kind` becomes `kinder`) come first.
- **`query_string` brings a pattern to the letters of the field's language,** as OpenSearch does: `IRM*` finds
  `Irmak` in a Turkish field. For the analyzers that are no language it lowercases, as before.
- **The comparison:** all 475,087 words of Snowball's lists, a third of them written with capitals, and about 200,000
  random words with odd letters and apostrophes. No token, offset or position differed. CI compares 55,000 of the
  words on both servers.
- **Which languages, and why these:** their word lists are under the BSD licence. The lists of Armenian, Basque,
  Catalan, Estonian and Lithuanian are made from Wikipedia under a share-alike licence, so they do not go into this
  repository; those languages follow with test words of our own.

## Consequences

- No existing index changes, because these names were refused before.
- **Upgrade every node of a cluster before creating an index with them,** as with ADR 0113.
- **Documented divergences:** 27 of OpenSearch's analyzers are still refused, and so are `stopwords`,
  `stem_exclusion`, and the languages' filters in `_analyze`. The highlighter lowercases a pattern without regard to
  the language, so a capital `I` in a pattern on a Turkish field finds the document but marks nothing.
