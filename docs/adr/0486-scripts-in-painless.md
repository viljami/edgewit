# 0486: Scripts in Painless

- Date: 2026-12-30
- Changes: [ADR 0220](0220-search-templates-and-stored-scripts.md), [ADR 0025](0025-reindex-snapshots-and-joining.md), and the non-goal "Scripts (Painless)" of the spec

## Context

Painless is the script language of OpenSearch. Of the 18 requests of its API that Edgewit does not answer, 3 are about scripts, and scripts also
stand inside updates, queries, sorts, aggregations and ingest pipelines. The spec excluded them, since a language brings loops,
memory and recursion into the server. What was asked for most was `ctx._source.count += 1`: without it, a client reads, adds
and writes, and tries again when another client was faster.

## Decision

- **The language is a crate of its own**, `edgewit-painless`: it reads a script, checks its types, and walks over the checked tree. It knows
  nothing of indices or HTTP. It has the types, conversions, operators, functions, lambdas and loops of the language, and
  154 classes of Java that OpenSearch allows, among them `List`, `Map`, `String`, `StringBuilder`, `Math`, `Collectors` and the
  streams. Errors have OpenSearch's class, text and place.
- **Scripts reach nothing but their values**: no files, no network, no threads, no reflection. There is no compiler to machine code and no
  `unsafe`.
- **Each run has limits**: 10 s, 64 MB for all values it makes, 1,000,000 rounds of loops in a function, a depth for calls, and 65,535
  signs of text (`script.max_size_in_bytes`). A run ends when its request is cancelled. OpenSearch has the limit for loops and for the text; an endless
  recursion or a huge list ends there with an error of the whole Java process.
- **Memory is counted before it is taken.** `String.format`, `replace`, `join`, `split` and what replaces a match can make a thousand times
  what they are given, so they ask for the room before they write. Every text that a method makes counts, copies such as `trim()` too. What walks
  through nested values stops after 20 million bytes or objects, or 500 levels. A document gets 10,000,000 values and 200 MB of texts at most:
  a script holds a text once that it leaves in a million places.
- **Contexts are `painless_test` and `update`** for now. `_scripts/painless/_execute`, `_scripts/painless/_context`, stored scripts, `_update`, the
  updates of `_bulk`, `_update_by_query` and `_reindex` take scripts. Queries, sorts, aggregations and pipelines refuse them as before.
- **An update runs its script while its shard waits**, on the document as it is at that moment. Two clients that add to one number
  never conflict, and `retry_on_conflict` has nothing to do. The 10 s limit is there for this reason.
- **A script runs once for a version of a document.** When it adds fields, the mappings get them first and the document is then written as the script
  left it, even if it used `Math.random()`. A `_bulk` batch stops at such an update, maps the fields, and goes on.
- **`_update_by_query` and `_reindex` run the scripts of a batch before they write it**, as OpenSearch does: a script that fails ends the request,
  the batches before it stay, and nothing of its own batch is written.
- **A script may move the documents of a `_reindex`** to another index. Whoever sends it needs the permission to write there; a document that may
  not go there is listed in `failures`.
- **A script that deletes needs the permission of the update**, as the items of a `_bulk` do (ADR 0032).
- **100 scripts are kept ready**, by context and text, as in OpenSearch. There is no limit on how many are read in 5 minutes
  (`script.max_compilations_rate`): reading one takes less than a millisecond, while OpenSearch makes a Java class of it.

## Differences that stay

- A `noop` with `_source` shows the document as it is stored. OpenSearch shows what the script had changed, although it is not kept.
- A deletion with `_source` as a filter answers `deleted`. OpenSearch deletes the document and answers a 500.
- `_execute` for `filter`, `score` and the other contexts with `context_setup` is a 400 that says so; `_context` lists the two contexts.
- `script_stack` has the lines of the script and leaves out those of Java. Causes without a text (`no_viable_alt_exception`) are left
  out too, and calls on `null` whose type is known have no text (`Cannot invoke "java.util.List.get(int)"…` in OpenSearch).
- An iterator and an entry of a map have the names of their interfaces in errors (`java.util.Iterator`, not `java.util.ArrayList$Itr`).
- A list that holds itself is refused when it is put there, with the text that OpenSearch has when the document is written.
- Hexadecimal numbers can be read (`0x1F`); OpenSearch 3.10.1 fails on them. `cosh` may differ in the last digit.
- A regular expression gives up after 1,000,000 steps. OpenSearch counts the signs it reads (`script.painless.regex.limit-factor`).
- 154 of the 350 classes are there. `java.time`, `java.math` and `java.text` are the largest groups that are missing; the first two come with the scripts of
  ingest pipelines. A script that names a missing class is a 400.
- A script with the parameters of the URL that OpenSearch does not know is a 400 before its body is read.

## Not chosen

- **An embedded JavaScript or WebAssembly engine**: scripts written for OpenSearch would not run, and an engine adds megabytes to an image of about 20 MB.
- **A list of known scripts**, as the pipeline aggregations have (ADR 0148): `ctx._source.count += params.n` would work and the next script would not.
- **Running the script before the shard is locked, and trying again on a conflict**, as OpenSearch does: it needs `retry_on_conflict` for what is one
  step here.
