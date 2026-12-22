# 0108. Fault tests for the cluster

Status: accepted. Spec §3 (cluster mode), §7 (tests). Builds on ADR 0023 (replicas), ADR 0102 (replicas after a
failover) and ADR 0107 (the upgrade test, whose cluster and writers these tests share).

## Context

The promise of cluster mode is that an acknowledged write survives the loss of a node. It was tested by killing nodes
between writes. Real clusters of small machines fail in less tidy ways: a cable is pulled, an SD card gets slow, a node
dies halfway through a bulk, a board without a battery starts with the wrong time.

## Decision

- **Four end-to-end tests** (`cluster_faults`), each on three nodes of the image, with users and transport TLS on:
  the cluster manager cut off from the other nodes, a slow disk, each node killed during bulks, and clocks an hour
  ahead and an hour back.
- **Each asserts the same two things:** every copy of every index holds what the writers were told is stored, and
  every node reports `green`, three nodes and the same cluster manager.
- **A cut-off node still answers clients.** Nodes talk over one Docker network and clients over published ports of
  another, so the test can write to the node that is alone. That is the case that could acknowledge a write nobody
  else has. The test waits until each of those writes is answered, not only for as long as a client would.
- **The image is not changed for the tests.** A small library, compiled by the test and preloaded into the nodes, adds
  to the time a sync takes and to the wall clock. Neither needs a privileged container or a device of its own.
- **Each fault proves itself:** the test fails if the disk is not slow, the clock not wrong, or no other manager was
  elected.

## Consequences

- The tests need a C compiler on the machine that runs them. CI's machines have one.
- They run one cluster at a time and turn the disk-space limits off, so a full machine does not fail them.
- They check what is stored, not how fast the cluster answers during the fault. Issue 303 covers how long writes wait
  for a node that went silent.
- Disks that lie about a sync, and faults that corrupt data, are not covered.
