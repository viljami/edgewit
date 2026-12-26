# 0341. Vectors from models, in writes and in searches

Status: accepted. Spec §5 (ingest pipelines, search pipelines, queries). Uses ADR 0340 (models over the network), ADR 0187 (`knn`), ADR 0157 (pipelines in a cluster), ADR 0199 (what a query needs is read before it).

## Context

Search by meaning needs a vector for each document and one for each question, both of the same model. With ADR 0340 a program could ask Edgewit for them, and still had to write them and to put them into a `knn` query. OpenSearch does both itself: the ingest processors `text_embedding` and `text_chunking` of its neural search plugin, and the query `neural`.

Pipelines run on a blocking thread, one document after the other, and wait for nothing. A model is far away: 1,000 documents that ask it one after the other, 100 ms each, take 100 seconds.

## Decision

- **A document that needs a model waits, and is run again.** A processor asks `ingest::models::Models` for the vectors of its texts. When they are not known, it writes down what it needs, and that run is thrown away. Whoever runs the pipelines collects the questions of up to 256 texts, asks the models for all at once, eight requests at a time, and runs the waiting documents again, which now find the answers. So no processor and no pipeline had to become asynchronous, and the order of a `_bulk` stays. A pipeline has no effect outside its document, so a second run does no harm; the time of `_ingest.timestamp` is kept.
- **`batch_size` is the number of documents in a request**, 1 when it is not given, as in OpenSearch. A text that several documents have is asked once.
- **`skip_existing`** takes the vector of a text that the stored document already has, for each text by itself. OpenSearch does so only when the whole list is unchanged.
- **`text_chunking`** cuts with the tokenizers of `_analyze`, by words, characters or a delimiter.
- **`neural` becomes `knn` before the search is parsed.** Like `indexed_shape`, a layer around the API reads the request, sends each text to `_predict` as the caller, and puts a `knn` query with the vector in its place. So a query works wherever `knn` does, on any node, and the check of the permission is the one of `_predict`. What went wrong goes into the query instead of a vector, so a search in a `_msearch` fails alone.
- **`neural_query_enricher`** names the model for queries that do not. The layer reads it from the pipeline of the search; when the pipeline itself runs, the query is a `knn` already and the processor does nothing.
- **Who may call models.** A write whose pipeline asks a model, and a search with `neural`, need `cluster:admin/opensearch/ml/predict` when security is on.

## Consequences

- The model is asked before anything else of a search is checked, so one that is refused for another reason may have cost a call.
- The answers of one round are in memory together, at most 4 million numbers.
- Pipelines of 100 processors that each need the answer of the one before are the most that run.
- **Documented divergences.** Lists in lists of objects, and objects in them, get vectors where OpenSearch fails with a `class_cast_exception`. A target with a dot in a list of objects is an object, not a field with a dot in its name. A `field_map` with an empty name in an inner object is refused when the pipeline is stored. `max_chunk_limit` holds however many texts a document has. `skip_existing` finds only documents whose shard is on the node that runs the pipeline. `neural` on a field that is no `knn_vector` gives the error of `knn`. `neural` in the filter of an alias, in a saved query or in a `filter_query` is refused.
- `_update` runs no pipeline (issue 737), so a changed text keeps its old vector until the document is written whole.
- `neural` with `query_tokens`, `neural_sparse`, `semantic` fields, `text_image_embedding` and `sparse_encoding` are not there yet.
