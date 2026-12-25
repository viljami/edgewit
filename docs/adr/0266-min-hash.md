# 0266. `min_hash`

Status: accepted. Spec §4.

## Context

`min_hash` replaces the words of a text by their smallest hashes, so that near copies share most of their tokens. Edgewit refused it by name, as one of the last analysis parts on the roadmap.

## Decision

- **A port of Lucene 10.6's `MinHashFilter`**: the same murmur3 of the UTF-16 bytes, the same buckets, and the same order of tokens. An index moved from OpenSearch with `_reindex` has the same tokens.
- **Its bounded set is kept as it is**: a full set gives up its largest hash for a smaller one, even for one that it already has, so a word that comes twice can cost a hash. Another answer would be tidier, and the tokens would differ.
- **murmur3 of 128 bits is a module of its own** (`murmur`): `cardinality` had the first half of it.
- 211 random and chosen requests gave the same answers as OpenSearch 3.10.1: tokens, offsets, positions, scores, phrases, highlights, term vectors and refusals.

## Where Edgewit differs

- Half of a surrogate pair in a hash is `U+FFFD` in `_analyze` too. OpenSearch shows the half there and stores `U+FFFD`.
- `hash_count * bucket_count * hash_set_size` does not overflow: in OpenSearch a product of 2^64 counts as 0 and passes the limit (read in its source, not tried).
