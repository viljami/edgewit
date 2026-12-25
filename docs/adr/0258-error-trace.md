# 0258. `error_trace`

Status: accepted. Spec §4.

## Context

Clients that debug a request send `error_trace=true`. OpenSearch adds the Java stack of every error as `stack_trace`. Edgewit refused the parameter, so that such a client saw a second error in the place of the first.

## Decision

- Every route takes `error_trace`. With `true`, each error in the answer has a `stack_trace` of one line: the index and shard, the class and the reason, and those of its causes, as the first line in OpenSearch.
- A layer adds it to the finished answer (`error_trace`), so no handler knows of it. The line has nothing that the error does not say.

## Where Edgewit differs

- There are no lines after the first: Edgewit has no Java stack.
- The line is of the kind `Class[reason]` also where OpenSearch prints an error of Java itself as `java.lang.IllegalArgumentException: reason`.
- When every shard fails, the outermost line is `SearchPhaseExecutionException[all shards failed]` and its causes, where OpenSearch lists the nodes.
- A cause that OpenSearch names only in the stack is missing.
