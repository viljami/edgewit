---
title: Upgrading to 37.0
description: In Edgewit 37.0, the conditions of monitors run in all of Painless and lang expression is Lucene's language. A few scripts that only Edgewit accepted are errors now.
---

Edgewit 37.0 reads the conditions of [monitors](../../guides/alerting/#conditions-and-messages) and scripts in the language [`expression`](../../guides/scripts/#formulas) as OpenSearch reads them. Until 36.x a small language of Edgewit's own did both. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

A script that works in OpenSearch works here. You are affected if you wrote scripts for Edgewit only, or if a client relies on one of these answers:

| Script | Until 36.x | From 37.0 |
|---|---|---|
| A condition that cannot be compiled | The monitor is refused with a 400 | The monitor is saved, and each run makes an alert in the state `ERROR` that says why |
| `ctx.foo` in a condition | Refused when the monitor is saved | An error of the run: `ctx` has `monitor`, `trigger`, `results`, `periodStart`, `periodEnd`, `alert` and `error` |
| `bucket_script` or `bucket_selector` in `lang: expression`, with a param or path that the script does not use | Ignored | An error |
| `0.5 ? 1 : 2` in `lang: expression` | 1 | 2, since conditions are whole numbers, and 0.5 is cut to 0 |

## What to do

**Monitors:** run each of them once without its actions, and look at `error` in `trigger_results`. It is `null` when the condition works:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST 'localhost:9200/_plugins/_alerting/monitors/<id>/_execute?dryrun=true'
```

If a tool of yours creates monitors and waited for the 400 to find mistakes, let it run the monitor with `dryrun` too.

**Bucket aggregations in `lang: expression`:** remove the entries of `params` and `buckets_path` that the script does not use. Painless, the default, is not affected.
