---
version: 9.0.0
---

**Update if a role has both `dls` and `fls`:** a `dls` query that leaves documents out by a field that `fls` hides
[left nothing out](../../guides/users-and-roles/#document--and-field-level-security) of searches and counts. A masked field is also masked
when a document has an object there
