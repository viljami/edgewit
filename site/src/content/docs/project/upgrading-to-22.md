---
title: Upgrading to 22.0
description: Edgewit 22.0 highlights whole sentences, gives effect to every highlight option, and refuses the ones that do not exist.
---

Edgewit 22.0 cuts and chooses the fragments of `highlight` as OpenSearch 3.10.1 does. Nothing changes on disk, and no index needs a reindex. A client that also works with OpenSearch needs no change.

## What answers differently

| `highlight` | 21.x | 22.0 |
|---|---|---|
| a long text | fragments cut at words, the first ones | whole sentences, the best ones |
| `type: plain`, `order`, `no_match_size`, `highlight_query`, `matched_fields`, `boundary_scanner`, `tags_schema` | ignored | work |
| `encoder: html` | leaves `/` | writes `/` as `&#x2F;` |
| an unknown `type` | ignored it | `unknown highlighter type [x] for the field [text]` |
| an unknown `tags_schema` or `boundary_scanner` | ignored it | a 400 that names it |
| `type: fvh` on a field without `term_vector: with_positions_offsets` | ignored it | `the field [text] should be indexed with term vector with position offsets to be used with fast vector highlighter` |
| `boundary_scanner: chars` with `unified` | ignored it | `Invalid boundary scanner type: chars` |
| `encoder`, `tags_schema` or `max_analyzed_offset` inside a field | ignored it | an unknown field |

## What to do

- **Pages that show fragments:** leave room for a sentence. `"boundary_scanner": "word"` brings shorter fragments back.
- **Saved searches with `type: fvh`:** leave `type` out, or give the field term vectors.
- **Tests that compare fragments:** record them again.
