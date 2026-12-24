---
version: 12.2.0
---

The tokenizers [`uax_url_email`](../../guides/custom-analyzers/#addresses-in-one-piece), which keeps mail addresses and
URLs whole, and `classic`, and the analyzer `snowball`: Edgewit has all 15 tokenizers of OpenSearch. `standard` runs
Lucene's own tables too, so emoji and combining marks are the same tokens as in OpenSearch, and it takes a quarter less time.
Texts with an emoji that ends in a joiner, or with a combining mark after Thai, Chinese or Japanese, match as in
OpenSearch once they are indexed again. The filter `snowball` takes its language from `name` too
