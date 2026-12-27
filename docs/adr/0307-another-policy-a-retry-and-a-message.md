# 0307. An index changes its policy, is tried again, says that it failed, and a policy can be tried first

Status: accepted. Spec §5 (Index State Management). Builds on ADR 0016 (policies and their steps), ADR 0305 (messages to
channels) and ADR 0072 (the cron expressions of snapshot policies).

## Context

An index keeps the policy that it was initialized with. To correct a policy, one had to take each index out and put it under the
policy again, which started it from the first state. An index whose action had failed stayed there, and nobody was told.

## Decision

- **`POST _plugins/_ism/change_policy/{index}` notes the change in the entry of the index;** it happens when ISM runs. As in
  3.10.1 it waits until the actions of the current state are done, unless the state of the same name has the same kinds of
  actions in the new policy. The index stays in that state, or goes to `state`. Its jobs then have the permissions of who asked.
- **`POST _plugins/_ism/retry/{index}`** lets a failed policy go on, from the start of `state` if the body names one.
- **`error_notification`** of a policy is sent once, when an index fails. It takes what the `notification` action takes. A
  message that cannot be sent is logged, and the policy goes on as it would.
- **Three more conditions:** `min_state_age`, `no_alias`, and `cron` with a schedule of the job scheduler. A time of the schedule
  counts when it comes after the index began to wait in its state.
- **`explain` shows the wait as the action `transition`** with the index −1, as the plugin does.
- **`POST _plugins/_ism/simulate`** answers what a stored policy, or one in the body, would do next with indices: the state, the
  action, and what each transition finds. The runner and the simulation judge conditions by the same code, so they agree.
- 126 conditions, messages and requests, good and bad, are listed with OpenSearch's answers. The compat tests ask both again.

## Consequences

- An index that has completed its policy, or has failed, takes no change, as in 3.10.1: the change is noted and never happens.
  After a failure, retry first. The guide says so.
- In a cluster every node must run 23.4.0 before a policy may have one of the conditions or `error_notification`, and before these
  two requests are taken. An older node would drop them from the entry.
- **Documented divergences.** A `cron` condition with an `interval` schedule is refused: 3.10.1 stores it and never leaves the
  state. A missing or unknown time zone is a 400, where 3.10.1 answers 500. An empty `conditions` object is met at once, where
  3.10.1 waits forever. A simulation says of
  `max_total_size` and `min_free_disk`, which look at every disk, that they are known only when the policy runs. A request without
  an index in its path is an unknown path.
