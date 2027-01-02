# 0510: Fields that embed their own text

- Date: 2027-01-02
- Extends: [ADR 0341](0341-vectors-from-models-in-writes-and-searches.md) and [ADR 0344](0344-search-by-words-that-a-model-finds.md)

## Context

OpenSearch's field type `semantic` needs a `model_id` and nothing else: the mapping gets an object for the embedding, each written text is embedded, and a `neural` query on the field finds the model by itself. Edgewit had the parts, a
pipeline, a vector field and a query that names its model, and refused the type.

## Decision

- **The field is a field of its `raw_field_type`,** `text` unless told otherwise, with the `semantic` parameters beside its options. Every query that knows a `text` or a `keyword` works on it without knowing the new type.
- **The mapping is completed in the request,** before the index reads it: the server asks what the model is, and adds the object `<field>_semantic_info` with a `knn_vector` or `rank_features`, below a nested `chunks` when texts are cut.
  The catalog, templates and other nodes only see finished mappings. Who adds such a field needs `cluster:admin/opensearch/ml/models/get`.
- **Embedding is a last stage of ingest,** after the final pipeline, with the same waiting for models as `text_embedding` has. Copies of an index, shrunk or restored ones too, keep their embeddings.
- **The query is rewritten twice.** A `neural` query that names its model on a plain vector is answered outside the security layer, as before. One on a semantic field is answered inside it, because its model comes from the mappings: only
  indices that the user may search count, and an error never names another.
- **Indices of one search may differ** in their models and in whether they cut texts. The query then holds one query for each index (`Why::ByIndex`), and each picks its own.
- **A search template may hold what the server fills in later:** a `neural` query with or without a model, a `terms` lookup, an indexed shape. The check of the rendered body refused them all, also inside a `bool`.
- A node says no to such a field while an older version is in the cluster.

## Differences that stay

- **A document that cannot be embedded fails alone.** In OpenSearch one such document fails the whole `_bulk`, and an `_update` whose model fails never answers. In Edgewit the documents whose texts were in the same request to the model
  fail with it.
- An empty text with `chunking` is stored with no parts. OpenSearch answers 400 with `empty docs`.
- An index without the field finds nothing. OpenSearch asks for a `model_id`, or finds nothing, depending on the order of the indices in a hash map.
- A model of the other kind in `model_id` of a query is a 400. OpenSearch answers 500.
- `neural` on a semantic field of another cluster (`other:index`) needs the field with the embedding and a `model_id`.

## Consequences

A search by meaning takes one field and one query, where it took a pipeline, two fields and a model in each query. The model is asked once per text and search, as before. 84 mappings with OpenSearch's answers are a table in the tests;
writes and searches are checked against a stand-in for the model, whose answers are OpenSearch 3.10.1's.
