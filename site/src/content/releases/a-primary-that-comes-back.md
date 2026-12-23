---
version: 9.0.1
---

A primary that is killed in the middle of a write and is back within 5 seconds sends its replica the write it lacks; before, the two could answer a search differently until the next write to the shard
