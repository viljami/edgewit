# 0512: Vectors of tokens, and vectors of a text with its image

- Date: 2027-01-02
- Extends: [ADR 0344](0344-search-by-words-that-a-model-finds.md), [ADR 0341](0341-vectors-from-models-in-writes-and-searches.md) and [ADR 0430](0430-workflows-that-set-things-up.md)

## Context

OpenSearch has a second field for the words that a model finds: `sparse_vector`. Its features are the numbers of tokens, and its method `seismic` searches segments of many documents approximately. Edgewit refused the type, the `filter` in
`method_parameters`, the processor `text_image_embedding` and the analyzer `mbert-uncased`.

## Decision

- **A `sparse_vector` is a `rank_features` field whose names are whole numbers.** It is stored, scored and explained in the same way, and has a type of its own in the mappings.
- **Every search is exact.** OpenSearch uses `seismic` only in segments with at least `approximate_threshold` documents, 1,000,000 by default, and searches the others as Edgewit does. The method and its parameters are checked as in OpenSearch
  and kept, so a mapping can go back and forth. `k`, `top_n` and `heap_factor` of a query change nothing.
- **A `filter` in `method_parameters` is a `filter` of a `bool` around the query.** In an exact search that is the same.
- **The type of the field decides what a model is asked.** `sparse_encoding` and `neural_sparse` ask for numbers (`"sparse_embedding_format": "TOKEN_ID"`) where the field is a `sparse_vector`, and for words elsewhere, also for two fields of one document.
  A search asks for numbers when one of its indices has the field as a `sparse_vector`. A model behind a connector does not hear of it, as in OpenSearch: it must answer with numbers by itself.
- **The analyzers give numbers too.** The files of the vocabularies are now in the order of the models' numbers, so the number of a piece is that of its line, and no number is stored.
- **`mbert-uncased` is part of Edgewit:** 105,879 pieces of words in a hundred languages with OpenSearch's weights, 749 KB in the binary. It is unpacked when it is first used. ADR 0344 had left it out for its size; packed as `bert-uncased` is, it takes a third of OpenSearch's file.
- **`text_image_embedding` asks for a vector of a text and an image in one request,** the text first. A model inside Edgewit knows no images.
- **Two workflow templates more:** `multimodal_search` and `multimodal_search_with_bedrock_titan`.

## Differences that stay

- OpenSearch refuses a vector without tokens once the index has one with some, and the other way around (`cannot change field "v" from index options=…`). Edgewit takes both.
- OpenSearch finds nothing through an `alias` of the field. Edgewit finds what the field has.
- The engine `native` is refused with the words that OpenSearch has for it when its two settings are off, which they are by default. Edgewit does not know the settings.
- `_validate/query?explain=true` shows the query. OpenSearch shows an empty text.
- `meta` of the field is shown in the mapping. OpenSearch takes it and forgets it.

## Consequences

Mappings, pipelines and searches written for OpenSearch's sparse vectors work unchanged. On one node with many millions of documents an exact search reads more than `seismic` would; it also finds all of the best documents.
