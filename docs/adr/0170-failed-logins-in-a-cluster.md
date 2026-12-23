# 0170. Failed logins count on every node of a cluster

Status: accepted. Spec §6 (security). Closes a gap ADR 0033 left open.

## Context

A client that fails to sign in 10 times within an hour is blocked for 10 minutes (ADR 0033). Each node counted for itself, so
a client could guess 10 times on every node of a cluster. OpenSearch's plugin counts per node too.

## Decision

- **A node that counts a failed login tells every other live node** over the transport, in the background, and each counts it. All
  nodes then block the client at about the same moment.
- **The client's request does not wait for it,** and a notice that is lost is not sent again: the node that saw the
  failures has the full count and still blocks.
- **Nothing is stored.** A node that restarts starts at zero, as before.

## Consequences

- Guesses spread over the nodes no longer multiply. Guesses in flight at the same moment on several nodes can still add a few.
- A blocked client is not counted further, so a flood of guesses sends at most 10 notices per address and node.
- **A divergence from OpenSearch,** which allows the tries on each node.
- While a cluster is upgraded, a node of an older release does not know the notice and counts only its own.
