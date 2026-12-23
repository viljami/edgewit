---
title: Custom analyzers
description: Choose how text becomes words, with char filters, a tokenizer and token filters of your own.
---

An analyzer turns text into the words a search can find. You can build one per field from three kinds of parts, as in
OpenSearch (vNEXT):

1. **Char filters** change the text: `html_strip`, `mapping`, `pattern_replace`.

1. **One tokenizer** splits it into tokens.

1. **Token filters** change or drop tokens, in the order you list them.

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
| Tokenizers | `standard`, `whitespace`, `letter`, `lowercase`, `keyword`, `pattern`, `simple_pattern`, `simple_pattern_split`, `char_group`, `ngram`, `edge_ngram`, `path_hierarchy` |
| Filters on letters | `lowercase` (also `greek`, `irish`, `turkish`), `uppercase`, `asciifolding`, `scandinavian_folding`, `decimal_digit`, `cjk_width`, `trim`, `truncate`, `reverse`, `pattern_replace`, `elision`, `apostrophe`, `classic`, and the `*_normalization` of 9 languages |
| Filters that drop or join tokens | `stop`, `keep`, `keep_types`, `length`, `limit`, `unique`, `fingerprint`, `cjk_bigram` |
| Stemmers | `stemmer` and `snowball`, `porter_stem`, `arabic_stem`, `brazilian_stem`, `czech_stem`, `persian_stem`, with `keyword_marker` and `stemmer_override` for the words they get wrong |
| Built-in analyzers with settings | `standard`, `stop`, `pattern`, `fingerprint`, and the 34 languages with `stopwords` and `stem_exclusion` |

`stopwords` takes your own words, and lists by name such as `_finnish_`.

Not there yet: the filters that add words (`synonym`, `ngram`, `edge_ngram`, `shingle`, `word_delimiter` and their
like), normalizers for `keyword` fields, and word lists from files (`stopwords_path`). Edgewit refuses each with a 400
when you create the index.

## Queries have an analyzer too

A query's text goes through the analyzer of its field. Three settings change that, the first that exists wins:

1. `analyzer` in the query.

1. `search_analyzer` on the field, for instance `standard` on a field indexed with `edge_ngram`, so that `int` finds
   `interval` and `interval` does not find `into`.

1. An analyzer of the index named `default_search`.

An analyzer named `default` is for the fields that name none.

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
