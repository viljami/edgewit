---
version: 7.2.3
---

A `_bulk` that a cluster refuses writes nothing on any node. Before, one bad action at the end could leave the actions for other nodes written, and an action without its source line failed the whole request
