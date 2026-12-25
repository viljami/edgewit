---
version: 19.12.0
---

[`index.sort.*`](../../guides/sorting/#an-index-in-order) keeps the documents of an index in the order that its searches
ask for, so that they stop after their first hits. Sorting 200,000 documents by a `keyword` takes 5 ms instead of 1.1 seconds, also without it
