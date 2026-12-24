---
version: 10.0.0
---

Fix: [encryption on disk](../../guides/encryption/#turn-it-on) left files readable behind a link in the data directory, such as
`indices` on another disk. The `encryption.*` settings work as variables with dots too, which did nothing before
