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

| Option | Default | What it does |
|---|---|---|
| `pre_tags`, `post_tags` | `<em>`, `</em>` | the text around a marked word |
| `fragment_size` | 100 | the length of a fragment, in characters |
| `number_of_fragments` | 5 | how many to show; 0 shows the whole value |
| `require_field_match` | `true` | `false` marks the words in every field listed, not only in the one searched |
| `encoder` | `default` | `html` escapes the text, so a page can show it as it is |
| `max_analyzer_offset` | none | marks only words that start this far into a value or before (14.11.0) |
| `offsets` | `false` | adds the places of the words, see below |

`fragment_size`, `number_of_fragments`, `max_analyzer_offset` and `offsets` can also be set for one field, inside `fields`.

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
