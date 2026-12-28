---
version: 29.0.0
---

**Breaking:** two permissions have OpenSearch's names now. A test message of a notification channel needs
`cluster:admin/opensearch/notifications/test_notification`, no longer `…/test_message`. `HEAD /{index}/_alias` needs
`indices:admin/aliases/get`, as `GET` does, no longer `indices:admin/aliases/exists`. Change roles that name the old ones
