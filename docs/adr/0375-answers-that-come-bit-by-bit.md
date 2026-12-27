# 0375. Answers that come bit by bit

Status: accepted. Spec §4. Extends ADR 0340 and 0351.

## Context

A model writes for seconds, and an agent asks it more than once. Whoever reads the answer wants to see it grow. OpenSearch has
`models/{id}/_predict/stream` and `agents/{id}/_execute/stream` for that, which answer with server-sent events. ML Commons (Apache 2.0) was read:
its code says what the events look like, because OpenSearch streams only over another HTTP transport than its usual one, which the image does not
turn on.

## Decision

- **`edgewit_ml::stream` has the rules without IO.** `Plan::streamed` makes the request of a call one for a stream, by what
  `_llm_interface` says: `openai/v1/chat/completions` (`"stream": true` in the body), `gemini/v1beta/generatecontent` (the connector has the
  address that streams), `bedrock/converse` and `bedrock/converse/claude` (`/converse-stream`, in the binary frames of AWS).
  `Reader` takes the bytes in any pieces, gives the texts, and in the end the answer that the model would have given at once.
- **So an agent goes on as if nothing were streamed:** it reads that answer, calls the tool and asks again. `Listener` tells the client what the
  model says, what each tool brings and, with `include_token_usage`, the tokens.
- **What goes wrong before the first event is an ordinary error,** and later an event: `{"error": "…"}` of a model, and the last text of
  an agent.
- **The model waits for the client.** At most 64 events are kept for one that reads slowly. When it goes away, the call ends.
- **`read_timeout` is the longest pause,** not the longest answer. A call is not made again once it has begun.
- **It is off until `plugins.ml_commons.stream_enabled` is on,** as in OpenSearch.

## Verification

- Unit tests of the three ways to stream, in pieces of any size, with calls of tools and errors. Server tests of models and agents, with a model
  server that streams. A cluster test in which a user streams from every node, with their own rights and limits.
- Compatibility tests recorded from OpenSearch 3.10.1 of what is refused before a stream begins.

## Documented divergences

- **Any client gets a stream.** OpenSearch refuses all of them with its usual HTTP transport.
- **An agent whose model does not choose its tools tells everything at the end,** as one event and a last one. OpenSearch streams nothing then.
- **The format of AG-UI is left out,** like agents of the type `AG_UI`.
- **Gemini's calls of tools are read.** OpenSearch passes over them, and the agent ends.
- **Several calls of tools at once** are read, and the first is done.

## Alternatives

- **An agent that reads the events of `_predict/stream` through the API of the node:** they have the texts, but not the whole answer.

## Consequences

- A proxy in front of Edgewit has to pass events on at once (`proxy_buffering off` in nginx).
