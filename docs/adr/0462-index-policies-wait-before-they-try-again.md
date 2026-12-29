# 0462: Index policies wait before they try again

- Date: 2026-12-29

## Context

An action of an index policy has a `retry` of `count`, `backoff` and `delay`. Edgewit checked, kept and showed all three, but counted only the first: a step that
failed was tried again on the next run (ADR 0152). With a run every minute, the three tries of a snapshot were used up three minutes after the bucket went away.

## Decision

Edgewit waits as OpenSearch 3.10.1 does. After try *n* that failed, the next one comes after `delay` (`constant`), *n* × `delay` (`linear`), or 2ⁿ⁻¹ × `delay`
(`exponential`). The default is exponential from one minute: 1, 2 and 4 minutes. A transition that failed waits by the default, as it has no `retry` of its own.

The wait begins at `last_retry_time`, which `_plugins/_ism/explain` shows (ADR 0461). A run that comes earlier changes nothing and writes no history.
`_plugins/_ism/retry` starts over without a wait. The action's `timeout` goes on while it waits.

## Consequences

- With the default of one run every 5 minutes, a policy with the default `retry` gives up when it did before: every wait is shorter than the pause between two
  runs. A policy with a longer `delay` now takes as long as it says.
- An entry from before this version has no `last_retry_time`, so its next try does not wait.
