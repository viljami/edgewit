---
version: 29.0.1
---

[Loading and searching are faster again](https://github.com/viljami/edgewit/issues/884): a bulk request looks up its index once instead of for every document, and hands documents
to the indexing thread in groups. Searches ask the kernel for their processor time once a millisecond, not at every step
