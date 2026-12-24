---
version: 10.0.0
---

`query_string` and `simple_query_string` drop a clause that the analyzer leaves no words of, as OpenSearch does: on an `english`
field, `fox AND the` found nothing and now finds `fox`. A `boost` below 0 and a `geo_bounding_box` without an inside are a 400;
such a box found nothing or only what lies on its line, and such a `boost` gave scores below 0
