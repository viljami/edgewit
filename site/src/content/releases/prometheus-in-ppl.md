---
version: 39.0.0
---

[Metrics of a Prometheus server in PPL](../../guides/prometheus-in-ppl/), next to your documents: `source=prom.pump_pressure` reads a metric, also in a `join`. PromQL, rules, alerts and silences go through `_plugins/_directquery`. A sidecar plugin [cannot have that name](../../project/upgrading-to-39/) any more
