---
version: 19.18.0
---

[Aggregations on lists of objects](../../guides/mappings/#lists-of-objects) filter by words and by objects inside the objects without reading `_source`: 37 to 232 ms on up to a million objects instead of 5,064 to 9,208
