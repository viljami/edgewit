---
version: vNEXT
---

After a restart, the first request on many indices opens 8 at once. With 800 indices the first `_cat/indices` took about a quarter of the time
