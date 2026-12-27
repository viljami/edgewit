---
version: 23.9.0
---

**Security fix:** a user with `cluster_all` but without any permission on an index could read and delete every index through `/_all`, and read the settings of every index with `GET /_settings`. Both now need the permission on the indices. Upgrade if you have such users
