---
version: 23.9.0
---

`do_not_fail_on_forbidden` in `config.yml` answers searches without the indices that the user may not read, instead of refusing them. OpenSearch Dashboards can then use one index pattern for users with different roles
