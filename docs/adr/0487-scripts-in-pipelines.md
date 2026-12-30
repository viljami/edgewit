# 0487: Scripts in ingest pipelines

- Date: 2026-12-30
- Changes: [ADR 0042](0042-ingest-pipelines.md), which refused `script` and `if`, and [ADR 0486](0486-scripts-in-painless.md), whose scripts ran in updates and copies

## Context

Pipelines had 44 processors and no way to say "only if". A pipeline moved from OpenSearch was refused if one processor had an `if`,
and `if` is the option that pipelines use most after `field`. Painless is there since ADR 0486.

## Decision

- **`script` runs Painless on the document.** `ctx` holds the fields of the source, and `_index`, `_id` and `_routing` beside them. The script works on a
  copy: one that fails leaves the document as it was, for `ignore_failure` and `on_failure`.
- **Every processor takes `if`**: a script, its text, or the `id` of a stored one. It sees the same `ctx`, which it cannot change, and gives a boolean. A
  processor whose `if` fails counts as failed with the type `conditional`; its own `ignore_failure` and `on_failure` do not handle that, those of the
  pipeline do. OpenSearch does the same.
- **Scripts are read when the pipeline is stored**, and an error names the processor. A stored script is looked up again for each document, so a new version
  counts at once.
- **What one context has more is a part of the language's class table**: a class or a method may name its context (`ingest: String sha1()`), and the
  language asks whoever runs the script to do it (`Limits::help`). `Processors.json` and the `json` processor are one function. Queries and
  aggregations will bring classes of their own this way.
- **A verbose `_simulate` shows each `if`** with its result, and `skipped` for a processor that did not run. A failing `if` ends the request with its error.
- **`on_failure_message` is the text of the first cause**, `/ by zero` and not `runtime error`.
- **A cluster with nodes older than 35.1 refuses a pipeline with scripts**, since those could not load it.
- **Limits are those of ADR 0486**, for each run: 10 s and 64 MB.

## Differences that stay

- `ctx` has no `_version`, `_version_type`, `_if_seq_no` or `_if_primary_term`, which OpenSearch shows in a write. A pipeline that sets one is a 400: Edgewit's
  versions are checked on the node that holds the shard.
- A value that no JSON has (`(char)65`, an array of Java) fails the processor, which `on_failure` may handle. OpenSearch finds out when it writes the
  document, or, in a `_simulate`, with an error for the whole request.
- The place in `[1:15] [script] unknown field [zz]` counts the options in the order of their names; OpenSearch counts them in the order of a hash table.
- `java.time`, `java.util.Date` and `java.text` are still missing. They come with the scripts of searches, whose `doc['time'].value` is a `ZonedDateTime`. The `date`
  processor reads and writes dates meanwhile.
- `Processors.bytes` and `Processors.json` name no deeper causes.

## Not chosen

- **The small conditions of the pipeline aggregations** (ADR 0148) for `if`: `ctx.tags?.contains('x')` needs maps, lists and their methods.
- **Reading a stored script once, with the pipeline**: OpenSearch does it for `if` and `script`, and looks the script up again when it changes. Edgewit keeps 100
  scripts ready, so the look-up costs a comparison of texts.
