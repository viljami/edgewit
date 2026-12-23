---
version: 7.13.0
---

A snapshot can be [searched where it is](../../guides/backups/#search-a-snapshot-without-restoring-it): `_restore` with `"storage_type": "remote_snapshot"` makes an index whose files stay in the repository, and nodes with the `warm` role keep the parts they read in a cache of the size you set
