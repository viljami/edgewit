---
version: vNEXT
---

Searches no longer wait for writes to reach the disk. On a disk that takes 50 ms to sync, with 8 clients writing, the median search went from 2.3 s to 1.5 ms
