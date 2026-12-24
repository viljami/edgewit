---
version: 16.1.1
---

Four fixes. `SHOW TABLES LIKE '%a%a%a%…'` and `DESCRIBE` took time that doubled with every few `%`, so that one statement could keep a
core busy; now 25 of them take 2 ms. In SQL, `SELECT title.raw` shows the value of `title` and not `null`. `X-Opaque-Id` comes back in the
answer and in [`_tasks`](../../guides/moving-from-opensearch/#copy-the-documents). A `diversified_sampler` on a field that no document has
is empty and not a 500
