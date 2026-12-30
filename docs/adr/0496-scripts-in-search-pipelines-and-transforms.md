# 0496: Scripts in search pipelines and transforms

- Date: 2026-12-30
- Changes: [ADR 0228](0228-search-pipelines.md), which refused the request processor `script`, and [ADR 0321](0321-index-transforms.md), which refused the
  aggregation `scripted_metric`

## Context

A search pipeline sets the same options for every search, such as a filter. An option that depends on what a search asks for, such as a `size` of at most 50, needs a script. A transform has six aggregations, and a script is OpenSearch's way to a seventh.

## Decision

- **The request processor `script`** (context `search`) runs Painless on `ctx`, with the options of the `script` processor of ingest pipelines: `source` or the `id` of a stored script, `lang`,
  `params`, `options`.
- **`ctx._source` has the ten options that OpenSearch gives it**: `from`, `size`, `explain`, `version`, `seq_no_primary_term`, `track_scores`, `track_total_hits`, `min_score`, `terminate_after` and
  `profile`, of its types: `min_score` takes a `float` and no `double`. An option that a search leaves out reads as in OpenSearch too: `from` and `size` are −1. Neither the query nor any
  other part can be read or changed.
- **`ctx.request_context` keeps values for the processors after it.** `oversample` puts `original_size` there and `truncate_hits` reads it, so a script can change how many hits are left.
- **A script changes the body of the search**, before the search is read, checked and sent to other nodes. So `index.max_result_window` and the other limits hold for what the script leaves.
- **`scripted_metric` in a transform** runs as in a search (ADR 0489), and what `reduce_script` returns, a list or a map too, becomes the field of the document.
- The limits of ADR 0486 hold: 10 seconds and 64 MB for each run.

## Differences that stay

- `request_context` keeps numbers, texts, flags, dates, lists, sets, arrays and maps. Anything else, such as a `StringBuilder`, is a 400. OpenSearch keeps the object.
- A `reduce_script` that returns nothing gives the field `null`. OpenSearch's preview is a 500 then.
- `expression` has no context `search`, in OpenSearch neither.
