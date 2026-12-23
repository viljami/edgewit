# 0176. Where the highlighted words stand

Status: accepted. Spec §5 (search body).

## Context

`highlight` gives fragments with tags in them. An application that draws its own marks, in an editor, a PDF viewer or a
long page, needs the places of the words in the value it already has. It would have to search the fragment in the value
again, and a fragment may occur twice. Users of Elasticsearch have asked for it (issue 5736), and OpenSearch
answers `[highlight] unknown field [offsets]`.

## Decision

- **`"offsets": true`** in `highlight`, or in one of its `fields`, which decides for that field. It is off unless asked
  for, so an answer without it stays as OpenSearch's.
- **A key of its own, `highlight_offsets`, beside `highlight`.** Clients read `highlight` as lists of strings; that
  stays so. Per field it lists `{"value": 1, "start_offset": 4, "end_offset": 7}`.
- **`start_offset` and `end_offset` count UTF-16 units**, under the names and in the unit of `_analyze`. They fit
  JavaScript, Java and C# strings as they are.
- **`value` is the number of the value in the field's array, `null`s included**, so `_source.tags[value]` is the text the
  offsets count in. It is always there, 0 for a single value.
- **All marked words of the document count**, not only those in the fragments shown: `number_of_fragments` and
  `fragment_size` shape the fragments alone.
- **The places are those of the marks**, made from the same spans. A phrase gives one place a word, and overlapping
  tokens one place together. A `keyword` value is marked as a whole, and measured as it was sent, before its
  normalizer.
- **Inner hits and `top_hits` take it too**, since they take a `highlight`. The offsets come from the values the user
  may see: a hidden field has none, and those of a masked field count in the masked value.

## Consequences

- A body with `offsets` is refused by OpenSearch; the site says so.
- In an array of objects, `value` counts the values of the path over all objects. An object without the field is not
  counted. `nested` with `inner_hits` tells the objects apart.
