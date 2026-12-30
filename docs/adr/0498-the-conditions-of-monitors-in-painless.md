# 0498: The conditions of monitors in Painless

- Date: 2026-12-30
- Changes: [ADR 0195](0195-alerting.md), which ran a subset of Painless, refused `params` and checked a condition when its monitor was saved

## Context

Alerting came before Painless, with a small language of its own for conditions. Since ADR 0486 Edgewit has all of the language, and a condition was the last place where a
script that works everywhere else was refused.

## Decision

- **A condition is a script in the context `trigger`,** run by `edgewit-painless`. Its `ctx` is not a map but OpenSearch's object: `monitor`, `trigger`, `results`, `periodStart`, `periodEnd`,
  `alert` and `error`, each with the names that OpenSearch's allowlist has. `ctx.monitor.foo` is an error of the compiler.
- **A bucket-level trigger runs in the context `aggregation_selector`,** with a map, a list or one text as `buckets_path`, its own `params`, stored scripts, `filter` and
  `composite_agg_filter`.
- **Conditions are saved unread,** as in OpenSearch. This reverses ADR 0195, which refused a monitor whose condition cannot run. Clients that move monitors here save them in any order with stored
  scripts, and compare what they read back. `_execute?dryrun=true` tells what is wrong, and a run makes an alert in the state `ERROR`, so a wrong condition is not silent.
- **`message_template` and `subject_template` take `params`,** which are names at the top of the template.
- **Limits:** those of ADR 0486, 10 seconds and 64 MB, for a condition. The buckets of a trigger have the 10 seconds together. Scripts leave the thread that serves requests.
- **The error of a run is the whole `script_exception`,** in the JSON that OpenSearch writes, with the place in the script.

## Differences that stay

- Bodies that OpenSearch answers with a 500, such as an unknown field in `script`, are a 400 with the same reason.
- A script that stops for a bucket is the `error` of its trigger, with the reason. OpenSearch says "Empty list doesn't contain element at index 0." there.
- `filter` on keys with decimals is an error in both, with another text.
- A bucket-level trigger may have its `id` behind its `condition`. OpenSearch has named the condition by another id then, and each run fails.
- A `source` that is an object has the reason of its cause as its error.
- Some texts that begin with `[script]` have no position in Edgewit.
- `ctx.results` in the message of an alert is as before: JSON, not the objects of the condition.

## Consequences

- A monitor whose condition used what only Edgewit's small language had now fails at its run, with an alert that says why. None of the guides had such a condition.
- `GET _script_context` and `_script_language` list every context that Edgewit runs, taken from the same table as the engine.
- Some monitors behave otherwise than before, so this comes in a major version, together with ADR 0499.
