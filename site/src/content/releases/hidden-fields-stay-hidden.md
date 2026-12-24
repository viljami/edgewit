---
version: 11.0.0
---

Security fix: two searches read a field that [field-level security](../../guides/users-and-roles/#document--and-field-level-security) hides from the user. A sort with
`unmapped_type` showed its values in each hit; an aggregation with a `missing` value counted them, and the `missing`
aggregation told which documents have one. Such a field now answers as one that no document has
