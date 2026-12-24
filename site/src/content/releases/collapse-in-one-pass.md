---
version: 15.3.0
---

[`collapse`](../../reference/compatibility/) reads the index once instead of searching for each value: 80,000 values take 0.2 s where they took
47.7 s (test builds). It shows every value, not the first 65,535, gives the documents without a value a group, takes `search_after`, and its `inner_hits` take
`highlight`, `docvalue_fields`, `version` and a `collapse` of their own. `composite` pages reach every bucket, and `composite` and
`multi_terms` order IP addresses and dates by value.
