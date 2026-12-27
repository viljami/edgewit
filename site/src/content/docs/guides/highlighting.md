---
title: Highlighting
description: Mark the words a search matched, or get their places in the text and draw the marks yourself.
---

A search with `highlight` returns the matched words between tags:

```bash
curl -X PUT 'localhost:9200/notes/_doc/1?refresh=true' -H 'content-type: application/json' \
  -d '{"text": ["The red fox", "A fox and a goose"]}'

curl 'localhost:9200/notes/_search?filter_path=hits.hits.highlight' -H 'content-type: application/json' -d '{
  "query": {"match": {"text": "fox"}},
  "highlight": {"fields": {"text": {}}}
}'
```

```json
{"hits": {"hits": [{"highlight": {"text": ["The red <em>fox</em>", "A <em>fox</em> and a goose"]}}]}}
```

Edgewit shows the fragments that OpenSearch shows (22.0.0): whole sentences, and of a long text the ones that fit the search best.

| Option | Default | What it does |
|---|---|---|
| `pre_tags`, `post_tags` | `<em>`, `</em>` | the text around a marked word |
| `tags_schema` | `default` | `styled` numbers the tags: `<em class="hlt1">` |
| `fragment_size` | 100 | about how long a fragment is, in characters: short sentences are joined, a long one is cut at a word |
| `number_of_fragments` | 5 | how many to show, the best ones; 0 shows the whole value |
| `order` | `none` | the fragments in the order of the text; `score` puts the best one first |
| `no_match_size` | 0 | how much of the start to show when no word is found |
| `boundary_scanner` | `sentence` | `word` cuts at the words around a marked one |
| `type` | `unified` | `plain` cuts every `fragment_size` characters, not at sentences; see below |
| `highlight_query` | the search | marks the words of another query |
| `matched_fields` | none | marks also the words found in these fields, such as a multi-field with stems |
| `require_field_match` | `true` | `false` marks the words in every field listed, not only in the one searched |
| `encoder` | `default` | `html` escapes the text, so a page can show it as it is |
| `max_analyzer_offset` | none | marks only words that start this far into a value or before (14.11.0) |
| `offsets` | `false` | adds the places of the words, see below |

All but `encoder` and `tags_schema` can also be set for one field, inside `fields`; `matched_fields` only there. An option with an unknown value is a 400 that names it.

## The start of a text when nothing matches

A result list needs an excerpt for each hit, also for one that was found by its title. `no_match_size` shows the beginning, to the end of a word:

```bash
curl 'localhost:9200/notes/_search?filter_path=hits.hits.highlight' -H 'content-type: application/json' -d '{
  "query": {"match_all": {}},
  "highlight": {"fields": {"text": {"no_match_size": 6}}}
}'
```

```json
{"hits": {"hits": [{"highlight": {"text": ["The red"]}}]}}
```

## Which highlighter

- **`unified`** reads the text as sentences. It is right for articles, comments and descriptions.
- **`plain`** suits text without sentences, such as logs and code. A phrase is not cut in two; `"fragmenter": "simple"` allows it.
- **`fvh`** is for fields with `"term_vector": "with_positions_offsets"` and shows what `unified` shows.

## Long values

To mark a word, Edgewit splits the whole value into words again. `index.highlight.max_analyzed_offset` keeps a search from doing that to a book
(14.11.0):

```bash
curl -X PUT 'localhost:9200/notes/_settings' -H 'content-type: application/json' \
  -d '{"index.highlight.max_analyzed_offset": 100000}'
```

A search that would highlight a longer value is a 400, unless it sets `max_analyzer_offset`.

## Places of the words

Since 9.0.0, and only in Edgewit. An editor or a PDF viewer has the text already and needs to know where to mark it:

```bash
curl 'localhost:9200/notes/_search?filter_path=hits.hits.highlight_offsets' -H 'content-type: application/json' -d '{
  "query": {"match": {"text": "fox"}},
  "highlight": {"offsets": true, "fields": {"text": {}}}
}'
```

```json
{"hits": {"hits": [{"highlight_offsets": {"text": [
  {"value": 0, "start_offset": 8, "end_offset": 11},
  {"value": 1, "start_offset": 2, "end_offset": 5}
]}}]}}
```

- `value` is the place in the field's array, 0 for a single value.
- The offsets count UTF-16 units, as `_analyze` does, so `text[value].slice(start_offset, end_offset)` in JavaScript is
  the word. In Python, slice the text's UTF-16 form:
  `text.encode("utf-16-le")[2 * start:2 * end].decode("utf-16-le")`.
- Every marked word of the document is listed, whatever `number_of_fragments` and `fragment_size` show.
- `inner_hits` and `top_hits` take `offsets` too.

OpenSearch refuses the option: `[highlight] unknown field [offsets]`.
