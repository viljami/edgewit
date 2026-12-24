# 0221. `typed_keys`, and the URL parameters and headers clients send

Status: accepted. Spec §4 (URL parameters of `_search`, `_msearch`).

## Context

OpenSearch's Java client asks every search for `typed_keys=true` and cannot read aggregations without it. It and others also send
`request_cache`, `batched_reduce_size`, `max_concurrent_shard_requests` and `ccs_minimize_roundtrips`. Edgewit refused all of
them with a 400. Three things were taken and got wrong: `size` and `from` in the URL lost to the body's, `_msearch` read
`ignore_unavailable` and `allow_no_indices` in a header without doing anything about them, and `rest_total_hits_as_int` took a
`track_total_hits` that counts up to a number.

## Decision

- **Names get their types last.** The coordinating node renames the finished answer: `sterms#`, `lterms#`, `ulterms#` or `dterms#`
  after the field's type, `simple_value#` for most pipeline aggregations, and so on. The searches it runs for the buckets of
  `top_hits` need the plain names, and nodes of an older release send the same answers as before.
- **Where the field is unmapped,** the name is what OpenSearch has: `sterms` for `terms` and `rare_terms`, `sigsterms` for
  `significant_terms`. Over several indices, fractions win over whole numbers and those over an unmapped field.
- **Parameters that say how OpenSearch works are checked, not used.** `request_cache`, `batched_reduce_size`, `stats` and their
  like have no counterpart here and change no hit. Their mistakes get OpenSearch's errors.
- **The URL's parameters go into the body,** `size` and `from` now too, so every node reads one request, and the URL wins.
- **One reader of `_msearch` headers.** The security layer checks the indices that the search then reads: it calls the same
  function, where it had a copy.

## Checked

73 compat tests on OpenSearch 3.10.1 and on Edgewit; 420 more requests compared by hand, among them every aggregation on
three mappings, and 15 header keys with 11 values each.

## Consequences

- A client that sent `size` in both places and relied on the body's gets the URL's now.
- A `_msearch` header with an index that is a number searches that index. It was left out before.
- **Documented divergences:**
  - `phase_took`, `cancel_after_time_interval`, `verbose_pipeline` and `suggest_field` with its `suggest_text`, `suggest_mode` and
    `suggest_size` are refused in the URL. A header of `_msearch` takes the first two without effect.
  - A search pipeline other than `_none` is "not defined": there are none (ADR 0228 adds them).
  - `terms` on a whole number in one index and an `unsigned_long` in another is `ulterms`; OpenSearch fails with a 500.
  - `null` for a header key is as if it were not there (OpenSearch: a 500).
  - `typed_keys` that is no boolean is a 400 in `_msearch` too, where OpenSearch notices only with aggregations.
  - `stored_fields=_source` with `_source=false`, both in the URL, shows no source.
