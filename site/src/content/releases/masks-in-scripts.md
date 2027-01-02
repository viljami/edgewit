---
version: vNEXT
---

Users with [masked fields](../../guides/users-and-roles/#field-masking) can use scripts, `collapse`, suggesters, `explain`, `top_hits` and
`significant_terms`: they see the masks. `_explain` and `_termvectors` answer users whose roles hide documents or fields, without what is hidden
