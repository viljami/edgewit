---
version: vNEXT
---

`index.refresh_interval` refuses a value that is no time, such as `bogus` or `5`, with OpenSearch's 400. Before, the index was created and refreshed every second
