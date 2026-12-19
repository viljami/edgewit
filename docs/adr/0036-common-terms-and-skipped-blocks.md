# 0036. Common terms, skipped blocks and numeric sorts

Status: accepted. Measurements: `bench/compare/results/2026-12-19-common-terms.md`.

## Context

After ADR 0031, a run of the comparison against OpenSearch on unmerged segments (as the benchmark loads them) found
Edgewit slower on a one-word `match` (3.4 against 2.0 ms), `match` with `operator: AND` (24.6 against 14.4 ms) and a
descending sort by `size` (2.7 against 2.3 ms). `perf` on the release build showed:

- **One word:** 35% decoding doc ids. Pruning by score bounds skipped a block of 128 postings by seeking past it, and
  a seek decodes the block it lands in, so every skipped block was decoded anyway.
- **AND:** 75% in postings seeks. `english images gif` leads with its rarest term and seeks the others to each of its
  documents; `images` is in 88% of the documents, so the seeks decode nearly all of its blocks, one seek at a time.
  Bounding windows by the terms' blocks (Lucene's `BlockMaxConjunctionScorer`) skipped almost nothing: every block
  of such common terms holds a short document, so every window could still hold a top hit.
- **Numeric sort:** 45% building and comparing sort keys for documents that the last kept hit already beats.

## Decision

- **Skip runs of blocks with one seek.** A single term's pruning looks past every block in a row whose bound cannot
  beat the threshold and seeks once, to the first block that can.
- **Read common terms whole.** When every clause of a `match` is a single term that must match, each term other than
  the rarest that is in more than an eighth of a segment's documents is read once, in order, into a bit set (one bit
  per document). The rarest term leads and checks the bit sets; the other terms are sought as before. Postings of a
  common term are read at a matching document only, for its frequency. Scores are summed in clause order as before,
  so hits and scores do not change.
- **Reject on the raw value.** A sort on a whole-number field read block by block compares a document's value with
  the last kept hit's before building its keys.

## Consequences

- An AND of common terms costs about one sequential read of their postings per segment, where seeking cost one
  decoded block per lead document. A bit set takes `max_doc / 8` bytes per common term while the search runs.
- AND queries whose terms are all rare keep the leapfrog path, which reads little.
- The bounds of common terms stay too loose for block-max skipping in an AND; that would need tighter bounds (per
  smaller blocks, or with lengths) and is left until a workload needs it.
