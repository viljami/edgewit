# 0373. Models are called only so often

Status: accepted. Spec §4.

## Context

A model over the network costs money with each call, and one inside Edgewit costs processor time. OpenSearch has two limits on that: the
`rate_limiter` of a model holds for everybody together, and its controller (`_plugins/_ml/controllers/{id}`) for each user by name. Edgewit
refused the first and did not know the second.

ML Commons (Apache 2.0) was read, and the same requests went to OpenSearch 3.10.1 and to Edgewit.

## Decision

- **A limit is a token bucket** (`edgewit_ml::limit::Buckets`): as many requests as `limit` says at once, which grow back evenly over one
  `unit`. A limit that changes begins with a full bucket.
- **Each node lets its share through:** the limit divided by the nodes that are alive, at least one request at once. OpenSearch divides it too.
  Nodes need not talk to each other for a call.
- **The limit is checked where the model is called,** in `ml::predict` and `ml::stream`. So it holds for requests, pipelines, searches and
  agents, and one question for ten texts to a server that takes one at a time counts ten times: that is what the server bills.
- **The user is the one who is signed in.** Without security there are only the limits of the models.
- **Controllers are kept in the registry** (`_ml/ml.json`) next to the models, so every node has them, and one goes with its model.

## Verification

- Compatibility tests recorded from OpenSearch 3.10.1: controllers from their making to their end, limits of a model, and what is refused.
- Unit tests of the buckets with a clock of their own. A server test that is refused by the limit of a model, and a cluster test in which three
  nodes share both limits, for a user who streams and one who does not.

## Documented divergences

- **A controller exists from the answer on.** OpenSearch puts it on the nodes afterwards, and `is_controller_enabled` follows later.
- **A limit below the number of nodes lets one request of each node through** at once, and no more than the limit over time.

## Alternatives

- **One count for the cluster:** exact, but every call would wait for another node.
- **A window that is counted and emptied:** twice the limit goes through around its end.

## Consequences

- After a node leaves, the others let more through as soon as the cluster notices.
