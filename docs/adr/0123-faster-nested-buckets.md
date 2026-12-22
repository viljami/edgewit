# 0123. Faster nested buckets

Status: accepted. Spec §3 (search, aggregations). Changes how ADR 0009 and ADR 0035 run, not what they answer.

## Context

A bucket aggregation inside another makes a bucket for each pair of values. On one million documents with two keyword
fields of 1,000 values each that is about 630,000 buckets, of which the response shows a hundred, or ten. Three shapes
took seconds: `terms` in `terms`, `composite` and `multi_terms`. The time did not go into reading the documents:

- Each bucket read its key's text from the segment's dictionary again and kept a copy of its own, although only 1,000
  texts exist.
- The buckets of a search's only shard were merged into an empty result, one by one, before they were shown.
- `composite` and `multi_terms` run as a chain of `terms` (ADR 0035). Every bucket of the chain was rendered as JSON,
  copied into a row, and sorted, to show ten of them.

## Decision

- **Buckets share their keys' texts.** While a segment is read, the text of each keyword value is looked up once, the
  first time a bucket needs it, and every bucket of that value points to the same text. A bucket's form in the
  messages between nodes stays the same.
- **The buckets of one shard are the result.** Only a search over several shards merges.
- **A chain is cut before it is rendered.** `composite` walks the buckets in the order of its sources, starts after
  `after` and stops once the page is full, so it reads only the parts of the chain it shows. `multi_terms` compares its
  buckets by their counts, keys and metrics as they were collected, keeps the first `size`, and adds up the documents of
  the others for `sum_other_doc_count`. What is kept is then rendered and paged as before.
- **`multi_terms` ordered by a stat of a sub-aggregation** (`stats.max`, a percentile) still renders every bucket, as
  only the rendered bucket holds that value.

`cargo bench -p edgewit-core --bench buckets` measures the shapes.

## Consequences

- The answers are the same. On one million documents, best of five searches in one process on a 4-core cloud container:

  | Search | Before | After |
  |---|---:|---:|
  | `terms` in `terms` | 4.2 s | 0.8 s |
  | the same with a `sum` | 4.2 s | 1.2 s |
  | `composite`, first page | 6.5 s | 0.7 s |
  | the same with a `sum` | 9.4 s | 1.1 s |
  | `multi_terms` | 7.8 s | 1.0 s |

- A page of `composite` or `multi_terms` keeps less memory, so some that ended in a 429 `circuit_breaking_exception`
  (ADR 0103) now answer. The count of what a search keeps still covers everything it made.
- The time to collect the documents, and to merge several shards, still grows with the number of buckets.

## Amendment: fields with more than 65,536 values (5.2.0)

- **A keyword's ordinals are its slots, however many there are.** Slots stopped at 65,536 values, to keep a bucket's
  cache small. Past that, every document's value was turned into its text and looked up by it, which took most of the
  search. The cache has started as a map of the slots seen since ADR 0103, so its size follows the buckets, and the limit
  had no use left for keywords. Numbers keep it: their slots cover the range between the smallest and the largest value,
  most of which may be empty.
- **The texts are a map too,** from the values that buckets were made for, not a list of all the segment's values.
- **A block is counted per slot only up to 65,536 slots.** That count needs a list of all slots; past the limit each
  document is added to its bucket.
- `terms` on a field of 100,000 values over one million documents: 8.2 s before, 1.3 s after. A field with a different
  value in every document gains less (11.6 s to 8.8 s), because each text is still looked up once. The answers and the
  memory are the same.
