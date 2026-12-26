---
version: 23.4.0
---

[Lifecycle policies](../../guides/ingestion/#change-a-policy-under-way) change under way: `change_policy` moves an index to another policy in the state it is in, `retry` lets a failed one go on, `simulate` shows what a policy would do next, and `error_notification` tells a channel. A state can end by a schedule (`cron`), by its age (`min_state_age`) or when the index has no alias (`no_alias`)
