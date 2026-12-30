---
title: Custom analyzers
description: Choose how text becomes words, with char filters, a tokenizer and token filters of your own.
---

An analyzer turns text into the words a search can find. You can build one per field from three kinds of parts, as in
OpenSearch (7.7.0):

1. **Char filters** change the text: `html_strip`, `mapping`, `pattern_replace`.

1. **One tokenizer** splits it into tokens.

1. **Token filters** change, drop or add tokens, in the order you list them.

## A product catalog

Descriptions come as HTML, and customers type part numbers with and without hyphens:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/parts -H 'content-type: application/json' -d '{
  "settings": {"analysis": {
    "char_filter": {"no_hyphens": {"type": "pattern_replace", "pattern": "-", "replacement": ""}},
    "filter": {"filler": {"type": "stop", "stopwords": ["_english_", "new"]}},
    "analyzer": {
      "part_number": {"tokenizer": "whitespace", "char_filter": ["no_hyphens"], "filter": ["uppercase"]},
      "description": {"tokenizer": "standard", "char_filter": ["html_strip"], "filter": ["lowercase", "asciifolding", "filler", "porter_stem"]}
    }
  }},
  "mappings": {"properties": {
    "number": {"type": "text", "analyzer": "part_number"},
    "about": {"type": "text", "analyzer": "description"}
  }}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/parts/_doc?refresh=true' -H 'content-type: application/json' \
  -d '{"number": "ab-1200-x", "about": "<p>The new <b>décor</b> hinges</p>"}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/parts/_search -H 'content-type: application/json' -d '{
  "query": {"multi_match": {"query": "AB1200X hinge", "fields": ["number", "about"]}},
  "highlight": {"fields": {"*": {}}}
}'
```

The highlights mark the text as you sent it: `<em>ab-1200-x</em>` and `<p>The new <b>décor</b> <em>hinges</em></p>`.

## See the tokens

`_analyze` on the index shows what an analyzer, a field or any mix of parts makes of a text:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" 'localhost:9200/parts/_analyze?pretty' -H 'content-type: application/json' \
  -d '{"analyzer": "description", "text": "The new <b>décor</b> hinges"}'
```

It answers `decor` and `hing`. Add `"explain": true` to see the text after each char filter and the tokens after each
token filter. You can also try parts before you define them:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" 'localhost:9200/_analyze?pretty' -H 'content-type: application/json' -d '{
  "tokenizer": {"type": "path_hierarchy", "delimiter": "."},
  "filter": [{"type": "length", "min": 4}],
  "text": "com.example.app"
}'
```

## The parts

| Part | Types |
|---|---|
| Char filters | `html_strip`, `mapping`, `pattern_replace` |
| Tokenizers | `standard`, `whitespace`, `letter`, `lowercase`, `keyword`, `pattern`, `simple_pattern`, `simple_pattern_split`, `char_group`, `ngram`, `edge_ngram`, `path_hierarchy`, `thai` (9.0.0), [`uax_url_email` and `classic`](#addresses-in-one-piece) (12.2.0) |
| Filters on letters | `lowercase` (also `greek`, `irish`, `turkish`), `uppercase`, `asciifolding`, `scandinavian_folding`, `decimal_digit`, `cjk_width`, `trim`, `truncate`, `reverse`, `pattern_replace`, `elision`, `apostrophe`, `classic`, and the `*_normalization` of 9 languages |
| Filters that drop or join tokens | `stop`, `keep`, `keep_types`, `length`, `limit`, `unique`, `fingerprint`, [`min_hash`](../similar-documents/#near-copies) (19.7.0), [`concatenate_graph`](#whole-names) (19.10.0), `cjk_bigram` (`ignored_scripts` and `output_unigrams` in 10.0.0) |
| Filters that add tokens (7.10.0) | `synonym_graph`, `synonym`, `ngram`, `edge_ngram`, `shingle`, `word_delimiter_graph`, `word_delimiter`, `common_grams`, `keyword_repeat`, `multiplexer`, `pattern_capture`, [`dictionary_decompounder`](#compound-words) (10.0.0), [`hyphenation_decompounder`](#compound-words) (19.9.0), with `flatten_graph` and `remove_duplicates` to tidy up after them |
| Filters that weigh or mark tokens | [`delimited_term_freq`](#words-with-a-weight), `delimited_payload`, `type_as_payload` (19.10.0) |
| Filters with a [script](../scripts/#choose-words-and-places) (36.3.0) | `condition` for filters that only some tokens go through, `predicate_token_filter` to keep some |
| Stemmers | `stemmer` with every language of OpenSearch (all since 10.0.0), `snowball`, `porter_stem`, `kstem` (10.0.0), `arabic_stem`, `brazilian_stem`, `czech_stem`, `persian_stem`, and `dutch_stem`, `french_stem`, `german_stem`, `russian_stem` (10.0.0), [`hunspell`](#dictionaries) (19.8.0), with `keyword_marker` and `stemmer_override` for the words they get wrong |
| Built-in analyzers with settings | `standard`, `stop`, `pattern`, `fingerprint`, the 35 languages with `stopwords` and `stem_exclusion`, and `snowball` with `language` and `stopwords` (12.2.0) |

`stopwords` takes your own words, and lists by name such as `_finnish_`. A long list can be in [a file](#words-from-files).

## Which stemmer

A light stemmer takes off fewer endings, so it confuses fewer words. For English, from the strongest to the weakest:

| `language` | `organization` | `jumping` | `boxes` |
|---|---|---|---|
| `english` | `organ` | `jump` | `box` |
| `light_english`, the same as the filter `kstem` | `organization` | `jump` | `box` |
| `plural_english` | `organization` | `jumping` | `box` |

`light_finnish`, `light_german`, `light_swedish` and others do the same for their languages. Try your own words with
`_analyze` before you index:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_analyze -H 'content-type: application/json' -d '{
  "tokenizer": "standard",
  "filter": ["lowercase", {"type": "stemmer", "language": "light_finnish"}],
  "text": "Talossa on ikkunoita"
}'
```

## Words from files

Since 19.8.0. A list that is too long for the settings, or that several indices share, can be in a file:

1. **Put the file into `analysis` in the data directory**, one word or rule per line, in UTF-8. A line that starts with `#` is
   a comment:

   ```sh
   mkdir -p data/analysis
   printf '# spare parts\nscrew, bolt\ntelly => television\n' > data/analysis/synonyms.txt
   ```

2. **Name it in the filter**, with a path from that folder:

   ```sh
   curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_analyze -H 'content-type: application/json' -d '{
     "tokenizer": "standard",
     "filter": ["lowercase", {"type": "synonym_graph", "synonyms_path": "synonyms.txt"}],
     "text": "Telly screw"
   }'
   ```

   It answers `television`, and `bolt` and `screw` at one place.

| Setting | Of |
|---|---|
| `stopwords_path` | `stop`, and the built-in analyzers that take `stopwords` |
| `synonyms_path` | `synonym`, `synonym_graph` |
| `keywords_path`, `rules_path` | `keyword_marker`, `stemmer_override` |
| `keep_words_path`, `common_words_path`, `articles_path` | `keep`, `common_grams`, `elision` |
| `word_list_path` | `dictionary_decompounder`, `hyphenation_decompounder` |
| `type_table_path`, `protected_words_path` | `word_delimiter`, `word_delimiter_graph` |
| `mappings_path` | the char filter `mapping` |

- **From OpenSearch:** copy the folders of its `config` that the definitions name. A definition with `analysis/synonyms.txt`
  then finds `data/analysis/analysis/synonyms.txt`. [`path.analysis`](../configuration/) names another folder than
  `data/analysis`.
- **A changed file** counts after `POST /{index}/_close` and `_open`, or a restart. Documents keep the words they were indexed
  with. Synonyms that change often fit better in a [set](#change-synonyms-with-a-request), which needs neither.
- **Without closing the index:** give the filter `"updateable": true` and use its analyzer as a `search_analyzer`. After a change,
  `POST /_plugins/_refresh_search_analyzers/shop` reads its files again (25.4.0). The answer names the analyzers. An index whose
  file cannot be read counts as failed and keeps its words.
- **A missing file** is a 400 when you create the index. When it goes missing later, requests on that index answer 500 with
  the path until the file is back and you close and open the index. Other indices work.
- **In a cluster** every node needs the same files. [Snapshots](../backups/) do not have them.

## Dictionaries

Since 19.8.0. Rules cannot know that the plural of `pies`, Polish for dog, is `psy`, and no `language` above is Polish. The
filter `hunspell` looks words up in the dictionaries that LibreOffice and Firefox check spelling with. [LibreOffice's
collection](https://github.com/LibreOffice/dictionaries) has dozens of languages.

1. **Put the files into the data directory**, in a folder with the name that the filter gets as `locale`:

   ```sh
   mkdir -p data/analysis/hunspell/pl_PL
   cp pl_PL.aff pl_PL.dic data/analysis/hunspell/pl_PL/
   ```

   [`path.analysis`](../configuration/) names another folder than `analysis`. Every node of a cluster needs the files.

2. **Try some words:**

   ```sh
   curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_analyze -H 'content-type: application/json' -d '{
     "tokenizer": "standard",
     "filter": ["lowercase", {"type": "hunspell", "locale": "pl_PL"}],
     "text": "psów w książkach domów"
   }'
   ```

| Word | Stems |
|---|---|
| `psów` | `pies` |
| `książkach` | `książka` |
| `domów` | `dom`, `domówić` |

A word with several stems has all of them at its place, so a search for any finds it. `"longest_only": true` keeps the longest.
A word that is not in the dictionary stays as it is: put a stemmer after `hunspell`, if there is one, to shorten those too.

- **Memory:** a dictionary is read when an index first names it, and stays in memory: 13 MB for English, 32 MB for
  Hungarian, 95 MB for a Turkish one with 9 MB of words.
- **Capitals:** `Dog` in a text is the `dog` of the dictionary, but `paris` is not its `Paris`. With `lowercase` first, as
  above, names have stems only when a `settings.yml` in the folder says `ignore_case: true`.
- **A dictionary that is gone:** its index answers 500 and names the folder, and other indices work. Put the files back and
  start the node again.
- **A dictionary that changed** is read at the next start. Reindex the texts then, as after [any change](#changing-an-analyzer).

## Addresses in one piece

`standard` cuts `me@example.com` into `me` and `example.com`, so a search for one address finds all of its host. The
tokenizer `uax_url_email` keeps mail addresses and URLs whole:

| Text | `standard` | `uax_url_email` | `classic` |
|---|---|---|---|
| `me@example.com` | `me`, `example.com` | `me@example.com` | `me@example.com` |
| `https://example.com/a?b=1` | `https`, `example.com`, `a`, `b`, `1` | `https://example.com/a?b=1` | `https`, `example.com`, `a`, `b`, `1` |
| `U.S.A.` | `U.S.A` | `U.S.A` | `U.S.A.` |
| `XL-500` | `XL`, `500` | `XL`, `500` | `XL-500` |

`classic` is Lucene's older tokenizer: its filter `classic` then takes the dots out of `U.S.A.`. A URL needs no `http://`
when its host ends in a known top-level domain. All three split a word of more than 255 characters, or leave it out
(`classic`); `max_token_length` sets another limit.

## Compound words

Since 10.0.0. German, Finnish and Swedish write `Dampfschiff` as one word, and a search for `Schiff` misses it. Give
`dictionary_decompounder` the words to look for, and leave it out of the queries:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/fleet -H 'content-type: application/json' -d '{
  "settings": {"analysis": {
    "filter": {"parts": {"type": "dictionary_decompounder", "word_list": ["dampf", "schiff", "fahrt"]}},
    "analyzer": {
      "with_parts": {"tokenizer": "standard", "filter": ["lowercase", "parts"]},
      "whole": {"tokenizer": "standard", "filter": ["lowercase"]}
    }
  }},
  "mappings": {"properties": {"name": {"type": "text", "analyzer": "with_parts", "search_analyzer": "whole"}}}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT 'localhost:9200/fleet/_doc/1?refresh=true' -H 'content-type: application/json' \
  -d '{"name": "Dampfschiff Hohentwiel"}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/fleet/_search -H 'content-type: application/json' \
  -d '{"query": {"match": {"name": "Schiff"}}}'
```

With the parts in the queries too, a search for `Dampfschiff` finds every `Schiff`, because each part stands at the place of
the whole word. The list decides what is found: `"only_longest_match": true` keeps the short words inside long ones out,
and `min_subword_size` (2) and `max_subword_size` (15) bound the parts.

A listed word counts wherever its letters are: with `kinder`, `rat` and `atlas` in the list, `Kinderatlas` has a `rat`. Since
19.9.0, `hyphenation_decompounder` looks only between the places where a word can be hyphenated, *Kin-der-at-las*, and finds
`kinder` and `atlas`:

1. Get the patterns of your language in the XML of Apache FOP. [OFFO](https://offo.sourceforge.net/) collects them.
2. Put the file into [`analysis` in the data directory](#words-from-files), for example as `de.xml`.
3. Name it in the filter:

   ```json
   {
     "type": "hyphenation_decompounder",
     "hyphenation_patterns_path": "de.xml",
     "word_list": ["kinder", "rat", "atlas"]
   }
   ```

It takes the settings above, and `no_sub_matches` and `no_overlapping_matches` to leave out parts inside others and parts that
overlap.

## Words with a weight

Since 19.10.0. A tag can say more than whether it applies: a classifier that is 90% sure of `beach` and 20% sure of `dog` should
put the photo high for the first and low for the second. Write the weight behind the word, and `delimited_term_freq` counts it
that often:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/photos -H 'content-type: application/json' -d '{
  "settings": {"analysis": {"analyzer": {
    "weighed": {"tokenizer": "whitespace", "filter": ["delimited_term_freq"]}
  }}},
  "mappings": {"properties": {"tags": {
    "type": "text", "analyzer": "weighed", "search_analyzer": "whitespace",
    "index_options": "freqs", "norms": false
  }}}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/photos/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"tags": "beach|2 dog|9"}
{"index": {"_id": "2"}}
{"tags": "beach|9 dog|2"}
'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/photos/_search -H 'content-type: application/json' \
  -d '{"query": {"match": {"tags": "beach"}}}'
```

Photo 2 comes first. Three things to know:

- **`index_options` must be `freqs`**, because a word that counts nine times is still at one place. The field then has no
  phrase queries.
- **A weight is a whole number from 1**, and the weights of a document add up to at most 100,000. A document with another one
  is refused with a 400.
- **`norms: false`** leaves the length out of the score. With it, a photo with many sure tags counts as a long text.

For one number per document or a few named ones, [`rank_feature`](../mappings/) needs no analyzer.

`delimited_payload` keeps the number, or any text, as bytes with the word (`"encoding"`: `float`, `int` or `identity`), and
`type_as_payload` keeps the token's type. [`_termvectors`](../words-of-a-document/) and `_analyze` with `"explain": true` show
them in Base64 and in hexadecimal digits; no query reads them.

## Synonyms

Since 7.10.0. Give the synonyms to the queries, not to the documents: you can then change them without a reindex, and
a synonym of several words is found as a phrase.

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/offices -H 'content-type: application/json' -d '{
  "settings": {"analysis": {
    "filter": {"places": {"type": "synonym_graph", "synonyms": ["ny, nyc, new york", "hq => head office"]}},
    "analyzer": {"with_synonyms": {"tokenizer": "standard", "filter": ["lowercase", "places"]}}
  }},
  "mappings": {"properties": {"about": {"type": "text", "search_analyzer": "with_synonyms"}}}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/offices/_bulk?refresh=true' -H 'content-type: application/x-ndjson' \
  -d '{"index": {"_id": "1"}}
{"about": "Our office in New York"}
{"index": {"_id": "2"}}
{"about": "York has a new museum"}
'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/offices/_search -H 'content-type: application/json' \
  -d '{"query": {"match": {"about": "nyc"}}}'
```

It finds document 1 only: `new york` must stand side by side. With `"auto_generate_synonyms_phrase_query": false` in the
`match`, both words anywhere are enough and document 2 is found too.

`ny, nyc, new york` makes the names equal. `hq => head office` replaces the left side. Rules in the settings change only
while the index is closed.

### Whole names

Since 19.10.0. A search for `mr bean` should put the film *Mr Bean* above a review that mentions him. A `keyword` field compares
whole texts, but there `mr bean` and `Mister Bean` are two names. `concatenate_graph` joins the words of a text again after the
other filters are done, once for each way to write it:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/films -H 'content-type: application/json' -d '{
  "settings": {"analysis": {
    "filter": {"titles": {"type": "synonym_graph", "synonyms": ["mr, mister", "wwii, world war two"]}},
    "analyzer": {
      "words": {"tokenizer": "standard", "filter": ["lowercase"]},
      "whole": {"tokenizer": "standard", "filter": ["lowercase", "titles", "concatenate_graph"]}
    }
  }},
  "mappings": {"properties": {"name": {
    "type": "text", "analyzer": "words", "fields": {"whole": {"type": "text", "analyzer": "whole"}}
  }}}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/films/_analyze -H 'content-type: application/json' \
  -d '{"analyzer": "whole", "text": "Mr Churchill in WWII"}'
```

The answer has four tokens, from `mister churchill in world war two` to `mr churchill in wwii`. Search both fields, and
the whole name counts more:

```json
{"query": {"multi_match": {"query": "mister bean", "type": "most_fields", "fields": ["name", "name.whole^5"]}}}
```

| Setting | Default | |
|---|---|---|
| `token_separator` | a space | One ASCII character, or an empty text for none |
| `max_graph_expansions` | 100 | The most tokens for one text. A text that takes too much work to join is refused |
| `preserve_position_increments` | `false` | `true` writes a separator for each word that a filter before took out |

### Change synonyms with a request

Since 8.0.0, and only in Edgewit. Keep the rules in a set, and let the filter name it:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_synonyms/shop -H 'content-type: application/json' -d '{
  "synonyms_set": [
    {"id": "tv", "synonyms": "tv, television"},
    {"id": "pc", "synonyms": "laptop, notebook"}
  ]
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/products -H 'content-type: application/json' -d '{
  "settings": {"analysis": {
    "filter": {"shop": {"type": "synonym_graph", "synonyms_set": "shop"}},
    "analyzer": {"find": {"tokenizer": "standard", "filter": ["lowercase", "shop"]}}
  }},
  "mappings": {"properties": {"name": {"type": "text", "search_analyzer": "find"}}}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT 'localhost:9200/products/_doc/1?refresh=true' -H 'content-type: application/json' \
  -d '{"name": "Television, 42 inches"}'
```

Nobody finds it with `telly` yet. Change one rule, and the next search on every node does:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_synonyms/shop/tv -H 'content-type: application/json' \
  -d '{"synonyms": "tv, telly, television"}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/products/_search -H 'content-type: application/json' \
  -d '{"query": {"match": {"name": "telly"}}}'
```

- **One set, many indices.** The answer to a change lists them in `reloaded_indices`.
- **A change applies everywhere or nowhere.** Rules that one index cannot use, such as a word its analyzer drops, are a 400 that
  names the index.
- **For searches only.** A filter with a set goes into a `search_analyzer`. As the `analyzer` of a field it is a 400, because
  documents already indexed would not follow a change.
- **A set in use cannot be deleted,** and has at most 10,000 rules. `PUT /_synonyms/shop` replaces them all.
- **A rule has at most 1,000 equal words** (since 9.0.0, also in the index settings). Beyond that it is a 400: each word would
  stand for all others, a million times and more. A rule with `=>` can be longer.
- **Backups:** a snapshot has the sets in its [global state](../backups/). Restore it, or create the set, before an index that
  uses it.

## Search as you type

Index the starts of each word, and search for what was typed as it is:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/cities -H 'content-type: application/json' -d '{
  "settings": {"analysis": {
    "filter": {"starts": {"type": "edge_ngram", "min_gram": 2, "max_gram": 10}},
    "analyzer": {"starts": {"tokenizer": "standard", "filter": ["lowercase", "starts"]}}
  }},
  "mappings": {"properties": {"name": {"type": "text", "analyzer": "starts", "search_analyzer": "standard"}}}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/cities/_doc?refresh=true' -H 'content-type: application/json' \
  -d '{"name": "Helsinki"}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/cities/_search -H 'content-type: application/json' \
  -d '{"query": {"match": {"name": "hels"}}}'
```

`ngram` finds the middle of a word too. Its `max_gram` may be 1 more than its `min_gram`; the index setting
`max_ngram_diff` raises that.

## Normalizers

A `keyword` field keeps a value whole, which is what you want for sorting, aggregations and exact matches, but `Élan`,
`élan` and `ELAN` are then three values. A normalizer makes them one (7.12.0):

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/brands -H 'content-type: application/json' -d '{
  "settings": {"analysis": {
    "normalizer": {"plain": {"type": "custom", "filter": ["lowercase", "asciifolding"]}}
  }},
  "mappings": {"properties": {"brand": {"type": "keyword", "normalizer": "plain"}}}
}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/brands/_bulk?refresh=true' -H 'content-type: application/x-ndjson' \
  -d '{"index": {}}
{"brand": "Élan"}
{"index": {}}
{"brand": "ELAN"}
'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/brands/_search -H 'content-type: application/json' -d '{
  "query": {"term": {"brand": "élan"}},
  "aggs": {"brands": {"terms": {"field": "brand"}}}
}'
```

It finds both documents and counts them in one bucket, `elan`. `_source` keeps what you sent; aggregations, sort values,
`fields` and highlights show the normalized value.

A normalizer takes the char filters `mapping` and `pattern_replace` and the filters that only change letters: `lowercase`,
`uppercase`, `asciifolding`, `trim`, `truncate`, `elision`, `cjk_width`, `decimal_digit`, `scandinavian_folding` and the
`*_normalization` ones. `"normalizer": "lowercase"` works without a definition.

With `"split_queries_on_whitespace": true` on the field, a `match` for `elan rossignol` finds the documents with either
brand. Without it, it looks for one brand of that name.

A field's normalizer is fixed. To give one to an existing field, create a new index and copy the documents with
`_reindex`. In a cluster, upgrade every node first.

## Queries have an analyzer too

A query's text goes through the analyzer of its field. These change that, the first that exists wins:

1. `analyzer` in the query.

1. For a phrase, `search_quote_analyzer` on the field (7.10.0). With one that keeps stop words, `"to be or not to be"` is
   found as it is written.

1. `search_analyzer` on the field, for instance `standard` on a field indexed with `edge_ngram`, so that `int` finds
   `interval` and `interval` does not find `into`.

1. An analyzer of the index named `default_search`.

An analyzer named `default` is for the fields that name none.

A phrase does not run from one value of a field into the next: 100 positions lie between them. `position_increment_gap` on
the field changes that (7.10.0).

## Changing an analyzer

Documents keep the tokens they were indexed with. To change an analyzer for all of them, create a new index and copy the
documents with [`_reindex`](../ingestion/). To add an analyzer for a new field, close the index, and open it again
afterwards:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/parts/_close
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/parts/_settings -H 'content-type: application/json' \
  -d '{"analysis": {"analyzer": {"tags": {"tokenizer": "keyword", "filter": ["lowercase", "trim"]}}}}'
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/parts/_open
```

In a cluster, upgrade every node before you create an index with its own analyzers: an older node does not know them.
