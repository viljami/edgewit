---
version: 14.0.0
---

[`histogram` and `date_histogram` of ranges](../../guides/aggregations/#how-busy-each-hour-is), such as the bookings of each hour, with
`hard_bounds`, `order` and `offset` on every field. **Breaking:** an `order` object with two names sorts by the
last; an empty `order`, bounds of a `histogram` that are not numbers, and
parameters that a source of `composite` does not have are a 400, as in OpenSearch.
[Upgrading to 14.0](../../project/upgrading-to-14/)
