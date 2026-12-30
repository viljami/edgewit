---
version: 35.1.0
---

[Scripts](../../guides/scripts/) change documents where they are: `ctx._source.count++`, in Painless, in `_update`, `_bulk`, `_update_by_query` and
`_reindex`. `_scripts/painless/_execute` tries one out, and `_scripts` keeps it. A run ends after 10 seconds or 64 MB
