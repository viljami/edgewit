# 0291. Saved queries on fields that the index does not have

Status: accepted. Spec §4 (`percolator`). Follows ADR 0240 and 0287.

## Context

A query in a `percolator` field is refused when it names a field that the index does not have. `index.percolator.map_unmapped_fields_as_text: true` takes such a field for `text`, so that searches can be saved before anybody has mapped what they look for. It was one of the last index settings that Edgewit refused as unknown.

OpenSearch runs the saved query on the document as its mapping would be after indexing the document. A string that dynamic mapping makes `text` has words for the query, one that a template makes a `keyword` is one word, a number or a date has none, and with `dynamic: false` there is nothing.

What it does with queries on terms is less plain. It decides by the words of a saved query whether to try it, and for that alone it asks for the type of the field without taking it for `text`. `term`, `terms`, `prefix`, `wildcard`, `fuzzy` and `range` then count as matching nothing. So `{"term": {"color": "red"}}` never finds a document, while beside a `match` in the same `bool` it adds to the score, and in `must_not` it excludes.

## Decision

- **One lookup.** `Mappings::for_saved` are the mappings of the index with `text` for every path they lack. Saving, trying and keeping the words of a saved query all read them; everything else reads the ordinary ones.
- **The document's own mapping.** Each document of a request is read with the fields that it would add (`dynamic_fields`, as at indexing), each by itself, and nothing is added to the index. Keywords among those fields are indexed as one word of text besides.
- **Queries on terms as in OpenSearch.** A saved query with one on an unmapped field must also match with those left out as matching nothing, and without its `must_not`. That second run happens only for such queries.
- **`exists`** on an unmapped field finds nothing, and `field_value_factor` takes its `missing`, as in OpenSearch.
- The setting is fixed when the index is created, or while it is closed.

One list of 70 queries and 12 documents holds OpenSearch and Edgewit against each other, scores included, in the compat tests and in the unit tests.

## Consequences

- Without the setting nothing changes: no query is run twice, and no mapping is copied.
- **Documented divergences.** OpenSearch keeps the outcome for queries on terms from the time of saving. When the field is mapped later, such a query stays without matches until it is saved again; in Edgewit it works from then on. Several documents in one request may have a field as text in one and as a number in another, where OpenSearch fails.
- `index.codec.compression_level` stays unknown (ADR 0285): OpenSearch refuses it with every codec that it has without plugins.
