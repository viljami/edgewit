---
version: 10.0.0
---

Security fix: a user whose role [masks a field](../../guides/users-and-roles/#field-masking) could read its real values with a
`top_hits` aggregation or `inner_hits` sorted on it, and words of it with `explain` and a fuzzy query. Both are a 403 now, as
a sort of the search itself was
