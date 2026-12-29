---
version: 33.0.1
---

[Searches are as fast as in 3.43 again](https://github.com/viljami/edgewit/issues/884), and faster over many fields: one over 40 indices with 500 fields each takes 1.3 ms instead of 5.8,
and a phrase of two common words in a million log lines 10 ms instead of 15. Columns stay open between searches, and copies of a mapping share its fields. A server at rest takes 12 MB less: it no longer builds its API reference at every start
