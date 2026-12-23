---
version: 7.7.0
---

[Custom analyzers](../../guides/custom-analyzers/): char filters, 12 tokenizers and the token filters that add no words.
`stopwords` and `stem_exclusion` for the language analyzers. **Reindex** a field with the `simple` or `stop` analyzer if its text
has vowel signs, as Hindi and Thai do: these split a word now, as in OpenSearch
