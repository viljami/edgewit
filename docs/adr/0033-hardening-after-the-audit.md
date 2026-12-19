# 0033. Hardening after the 2.8.1 security audit

Status: accepted. Spec §6.

## Context

The audit of 2.8.1 left medium and low findings after #177 (bucket cap) and #178 (users and roles): the cluster
transport read whole bodies with no limit, a join could move a known node to any address, failed logins were neither
counted nor slowed, the HTTP/2 stream limit was accepted but not applied, no connection limit existed, a symbolic link
inside `path.repo` could lead a repository out of it, the image was on Debian 12 pinned by tag only, and the compose
file published Edgewit on every interface with auth off.

## Decision

- **Transport bodies are limited.** The transport's own messages may be twice `limits.max_body_bytes` (a primary's
  writes carry one `_bulk`'s documents, each source escaped as a JSON string); a request forwarded from another node
  is an API request and gets the API's limit. A whole copy of a shard, which had no upper bound, now goes in parts of
  at most 8 MB: the first part replaces the replica (`/_cluster_internal/recover`), each later one extends it
  (`/_cluster_internal/recover/more`). A node of an older version answers 404 to a later part, so a mixed cluster
  fails the copy and retries it instead of keeping only the last part. Each part is committed, so a replica never
  holds more than one part in memory; the replica is reported in sync only after the last.
- **A join may not move a live node.** When a known Raft id joins from a new address, the manager asks the old
  address who it is. If the same node answers there, the join is refused and logged. A node that really moved (a new
  container address) no longer answers at the old one and joins as before. This does not authenticate nodes: mutual
  TLS on the transport (ADR 0022) does.
- **Failed logins lock a client out,** with the defaults of OpenSearch's `ip` auth failure listener: 10 failures within
  an hour block the address for 10 minutes, and a blocked client's credentials are not checked, so it cannot keep the
  bcrypt checks busy. At most 100,000 addresses are tracked. It applies to the token and to users and roles. A request
  without credentials does not count.
- **Connections are limited.** `limits.max_concurrent_streams` reaches hyper's HTTP/2 builder, HTTP/2 connections are
  pinged every 30 s and closed when a ping goes unanswered for 20 s, and the new `limits.max_connections` (1024) caps
  the connections each listener serves; further clients wait in the backlog. Hyper's 30 s header-read timer also closes
  idle HTTP/1 keep-alive connections.
- **Warnings, not refusals,** for a token under 32 bytes and for token and key files other users can read or anyone
  but the owner can change: refusing would break deployments that work today, and a warning names the fix.
- **`path.repo` follows symbolic links** on both sides before it compares a repository's location.
- **The image is Debian 13 (trixie),** both base images pinned by digest as well as tag, and Dependabot proposing new
  digests as Debian publishes security fixes. An `apt-get upgrade` at build was tried and dropped: it copied the
  upgraded packages into a second layer and grew the image by about a third. The compose file listens on 127.0.0.1 and shows a token secret.
- **`search.max_buckets`** set through `PUT _cluster/settings` takes effect on the node, for the empty buckets a
  histogram fills in.

## Consequences

- Insecure defaults stay: auth is off unless turned on, and a cluster may run its transport without mutual TLS. Both
  log a warning. Requiring them would be a breaking change, left for a major version.
- The lockout table and the bucket limit are per node. In a cluster, a client blocked on one node can still try another
  node until it is blocked there too.
