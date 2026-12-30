---
version: 35.0.0
---

[Search for words in PPL](../../guides/ppl/#search-for-words): `source=logs error status>=500 earliest=-1h`. **Breaking:** a condition with a
calculation or a function belongs in `| where`. `explain <query>` shows the search behind a query, and
`rest '/_cluster/health'` reads the health: PPL now has every command of OpenSearch 3.10.1.
`GET /favicon.ico` answers a browser
