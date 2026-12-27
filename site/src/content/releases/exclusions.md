---
version: 23.9.0
---

`logs-*,-logs-old` leaves `logs-old` out, in every request that takes a list of indices. Before, an excluded wildcard was passed over, so `DELETE /logs-*,-logs-keep*` deleted the `logs-keep*` indices too
