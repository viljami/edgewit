---
version: 13.0.0
---

A [`nested` query](../../guides/mappings/#lists-of-objects) that matches 23,483 of 200,000 documents takes 44 ms, before
1,881. With scored `should` clauses it goes from 2,654 ms to 100, and `must_not` alone from 4,107 to 60. Queries for text
still read the objects from `_source`
