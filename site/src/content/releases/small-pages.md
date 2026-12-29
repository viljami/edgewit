---
version: 33.1.0
---

The image takes [less memory](../../getting-started/installation/#from-source): its heap holds 6 MB at rest instead of 20, and 16 MB instead of 74 after searches on a million log
lines. Short searches take about 5% longer, `MIMALLOC_ALLOW_THP=1` brings the old way back
