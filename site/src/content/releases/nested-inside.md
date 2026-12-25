---
version: 19.17.0
---

[Lists of objects in lists of objects](../../guides/mappings/#lists-of-objects), such as the parts of the items of an order, are searched, sorted and counted without reading `_source`: on 874,942 objects a query takes 13 to 88 ms instead of 436 to 4,314, an aggregation 20 to 40 instead of 5,751 to 6,466. Orders written before need `POST /orders/_update_by_query`
