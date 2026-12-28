---
version: 28.1.0
---

PPL can [ask another index in a condition](../../guides/ppl/#ask-another-index-in-a-condition): `where host in [source=hosts | fields host]`,
`exists […]`, and a value such as `where ms > [source=access | stats avg(ms)]`. The search in brackets may name fields of the row around it
