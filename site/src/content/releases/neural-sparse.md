---
version: 22.9.0
---

[Words that a model finds](../../guides/sparse-search/): the query `neural_sparse`, the ingest processor `sparse_encoding`, the search
processor `neural_sparse_two_phase_processor` and the analyzer `bert-uncased`, with models of the functions `SPARSE_ENCODING` and
`SPARSE_TOKENIZE` behind a connector or inside Edgewit. Names with a dot in a `rank_features` field are now indexed; reindex older
documents that have some
