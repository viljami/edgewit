# 0370. Memories that run out

Status: accepted. Spec §4. Closes the first divergence of ADR 0353.

## Context

A container for the memory of agents (ADR 0353) keeps everything until somebody removes it. Conversations grow without end, on a machine with
a small disk, and people may have a right to be forgotten after a while. OpenSearch 3.10 added rules for that: `retention_policy`, pinned
memories, a job that removes, and a dry run that says what the job would remove.

ML Commons (Apache 2.0) was read, and the same requests, with memories of different ages, went to OpenSearch 3.10.1 and to Edgewit.

## Decision

- **The rules, the settings and the answers are OpenSearch's.** A container has limits by days and by number for `sessions`, `long-term` and
  `history`. What was said goes with its conversation. Nine settings `plugins.ml_commons.memory.*` turn it on (it is off, as there), say how
  often the job runs, and give rules to containers without any.
- **One plan for both.** `edgewit-agent-memory::expiry` writes the queries. A dry run counts what they find, and a run deletes it, so both
  agree by construction. `ml::containers::retention::sweep` walks through one container for both.
- **How many are too many, and which are the oldest, comes from one search.** OpenSearch asks twice, and needs a lock for the whole cluster: a
  run that counts before another one deletes, and reads the oldest after it, would remove memories that may stay. With one search no order of
  two runs does that, so a guard in each node is enough.
- **Before a page of memories goes, the query is asked again** for exactly those: one that was used or pinned meanwhile stays.
- **The job runs on the cluster manager,** or on a single node, as the node itself. When it ran last is in `.plugins-ml-jobs`, where OpenSearch
  keeps its schedule, so a small machine that is off at night still gets its run. Turning the setting on only begins to count: the first run
  comes one interval later, and there is time for a dry run. Turning it off forgets the last run.
- **All reads and writes go through the node's own API,** as for the rest of the containers. Searches refuse an answer that lacks a shard,
  because a conversation that is not found would take its words with it.

## Verification

- A compatibility test recorded from OpenSearch 3.10.1: rules that are kept, merged and refused, the dry run and a real run over
  conversations, words, facts and history of different ages, some pinned. The model of the container is never called.
- Unit tests of the rules, the queries and the report. Server tests of the job, of more memories than one page, of the rules of the cluster
  and of words without a conversation. A cluster test with security on.

## Documented divergences

- **No limit of 50 000 for each run.** OpenSearch removes at most that many for a limit by number, and the rest the next day. Edgewit goes
  on, 1000 at a time, so the warning about it never comes.
- **A conversation that another container began counts as there.** With `index_prefix` two containers can share indices. OpenSearch looks for
  the conversation in the own container only, and removes words whose conversation is still going on.
- **Words that name their conversation only in `namespace`** go with it, but are not looked for when it is gone already. Edgewit and OpenSearch
  write `session_id` beside it; documents from old versions can lack it.
- **No `Warning` header** for limits on `sessions` in a container without conversations. Edgewit sends none (ADR 0163).
- **`already_running`** is about the node that was asked. A run on another node at the same time does no harm.

## Alternatives

- **`index.data.retention`** (ADR 0012) removes old documents already, but knows nothing of numbers, of what is pinned, or of the words that
  belong to a conversation.
- **ISM** removes whole indices. All containers of a prefix share one.
- **A lock for the whole cluster,** as in OpenSearch: one more thing that can be left behind by a node that stops.

## Consequences

- A run costs a few searches for each container, and one more pass over old words for containers with rules. It rests between containers that
  lose something.
- What is gone is gone. The setting is off until somebody turns it on, and the guide begins with the dry run.
