---
version: 15.0.1
---

Security fix for `collapse`. On a single node its `inner_hits` showed documents that the alias's `filter`, or the role of the user
(document-level security), hides. On clusters too, a list of `inner_hits` could sort by a masked field, which shows its values; now that
is a 403. Upgrade if you rely on one of them
