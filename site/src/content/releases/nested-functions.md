---
version: 19.16.0
---

[A query on the objects of a list](../../guides/mappings/#lists-of-objects) is fast with `function_score` and `boosting`, and with patterns, `fuzzy` and `match_phrase_prefix` on text: a `field_value_factor` takes 28 ms instead of 1,020 on 200,000 documents
