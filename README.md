# Edgewit

[![OpenSearch API](https://viljami.github.io/edgewit/parity.svg)](https://viljami.github.io/edgewit/reference/compatibility/#api-parity)

A small, durable search and analytics server that speaks the OpenSearch REST API, built on
[tantivy](https://github.com/quickwit-oss/tantivy). It is one Rust binary for private networks and edge devices, on
amd64 and arm64 (including the Raspberry Pi 4 and 5).

**Docs, guides and blog:** [viljami.github.io/edgewit](https://viljami.github.io/edgewit/)

## What it does

- **Speaks OpenSearch.** Every endpoint follows OpenSearch 3.10.1: request format, response fields, status codes and
  error types. Of the requests in OpenSearch's official API specification it answers the share on the badge above, measured
  again for every change ([each area](https://viljami.github.io/edgewit/reference/compatibility/#api-parity)). CI runs each compatibility test against a real OpenSearch and against the Edgewit image, on amd64 and
  arm64.
- **Keeps what it acknowledged.** Each write is fsync'd to a write-ahead log before the answer, and recovery replays it
  after a crash.
- **Search:** structured, geo and full-text queries, `query_string`, regular expressions, misspelled words, [ranked by the words they find](https://viljami.github.io/edgewit/guides/ranking-by-parts-of-words/), `nested`
  with `inner_hits`, `function_score`, which ranks by a rating, a date or a distance, [words near each other](https://viljami.github.io/edgewit/guides/words-near-each-other/), [several fields as one](https://viljami.github.io/edgewit/guides/several-fields/), [similar documents](https://viljami.github.io/edgewit/guides/similar-documents/), [the newest and nearest first](https://viljami.github.io/edgewit/guides/newest-and-nearest/), [filters with values from documents](https://viljami.github.io/edgewit/guides/values-from-documents/), and [exact vector search](https://viljami.github.io/edgewit/guides/vector-search/) with `knn`, also for documents with several vectors, and `hybrid`, which [joins words and meaning in one ranking](https://viljami.github.io/edgewit/guides/vector-search/#words-and-meaning-in-one-search). [Scripts](https://viljami.github.io/edgewit/guides/scripts/#search-with-a-script) in Painless score, choose and sort (36.1.0), and [pick the words](https://viljami.github.io/edgewit/guides/scripts/#choose-words-and-places) of a text (36.3.0). BM25 scores as in OpenSearch,
  all 35 language analyzers of OpenSearch, from Arabic to Turkish, Chinese, Japanese, Korean and Thai included, custom analyzers with
  synonyms (which [change with a request](https://viljami.github.io/edgewit/guides/custom-analyzers/#change-synonyms-with-a-request)), n-grams and [dictionaries](https://viljami.github.io/edgewit/guides/custom-analyzers/#dictionaries) for languages without a stemmer, and normalizers for `keyword` fields. Each `text` field can say [how its words count](https://viljami.github.io/edgewit/guides/mappings/#how-words-count). `ignore_malformed` and `ignore_conflicts` keep a document when a value does not fit the mapping. Results [sort](https://viljami.github.io/edgewit/guides/sorting/) by a field, a distance or the cheapest offer in a list. [Dates and numbers show in a format](https://viljami.github.io/edgewit/guides/formats-in-hits/), such as `1,234.50`. Scroll, point in time, `collapse`, `post_filter`, `rescore`, "did you mean" suggestions, [completion as people type](https://viljami.github.io/edgewit/guides/search-as-you-type/) and highlighting, with the [places of the words](https://viljami.github.io/edgewit/guides/highlighting/#places-of-the-words) if you ask. [Search templates](https://viljami.github.io/edgewit/guides/search-templates/) keep queries on the server. [Search pipelines](https://viljami.github.io/edgewit/guides/search-pipelines/) add a filter to every search of an index, or change its hits. `_termvectors` lists [the words of a document](https://viljami.github.io/edgewit/guides/words-of-a-document/), and `profile` tells [which part of a search is slow](https://viljami.github.io/edgewit/guides/slow-searches/), and the slow log names [the searches that take too long](https://viljami.github.io/edgewit/guides/configuration/#find-slow-searches-and-writes). [One request can be followed](https://viljami.github.io/edgewit/guides/following-a-request/) by its `X-Request-Id` through the answer, the tasks and the log (30.0.0). An index can [refuse a search with a wrong field name](https://viljami.github.io/edgewit/guides/configuration/#refuse-searches-with-a-wrong-field-name) instead of finding nothing. [A search that takes a while](https://viljami.github.io/edgewit/guides/long-searches/) goes on without its client, who fetches the result later (22.3.0). `_rank_eval` tells with one number [how well searches rank](https://viljami.github.io/edgewit/guides/measuring-a-ranking/). [SQL and PPL](https://viljami.github.io/edgewit/guides/sql/), with 137 functions, [commands that read log lines, compare rows, add up and join indices](https://viljami.github.io/edgewit/guides/ppl/) (25.11.0), [searches for words](https://viljami.github.io/edgewit/guides/ppl/#search-for-words) such as `source=logs error status>=500` (35.0.0) and [an explanation of each statement](https://viljami.github.io/edgewit/guides/sql/#see-what-a-statement-does) (25.6.0).
- **Aggregations:** `terms`, histograms (of fixed width, fitted to the data, or [of ranges such as bookings](https://viljami.github.io/edgewit/guides/aggregations/#how-busy-each-hour-is)), ranges, `filter`, `composite`, `multi_terms`, `nested`, [map grids, distances, address blocks, rare values, and the values and words that set a result apart](https://viljami.github.io/edgewit/guides/aggregations/), percentiles and their ranks, `weighted_avg`, `matrix_stats`, results [of your own scripts](https://viljami.github.io/edgewit/guides/scripts/#compute-over-many-documents) (36.2.0), `geo_bounds`, `cardinality`,
  `top_hits` and pipelines such as `bucket_sort` and `max_bucket`. `terms` counts are exact on any number of shards.
- **Ingest:** an index that [reads a Kafka topic](https://viljami.github.io/edgewit/guides/reading-from-kafka/) or an [Amazon Kinesis stream](https://viljami.github.io/edgewit/guides/reading-from-kinesis/) by itself (35.1.0), streamed `_bulk`, also as [one request that stays open](https://viljami.github.io/edgewit/guides/ingestion/#one-request-that-stays-open) (25.11.0), dynamic mappings and templates, `flat_object` for labels with unknown keys, `geo_shape` for areas, [uploads of GeoJSON maps](https://viljami.github.io/edgewit/guides/ingestion/#upload-a-map) (25.7.0), [`ip2geo`](https://viljami.github.io/edgewit/guides/ingestion/#places-that-stay-up-to-date) with databases that the cluster keeps up to date (25.7.0), [`xy_point` and `xy_shape`](https://viljami.github.io/edgewit/guides/mappings/#places-on-a-floor-plan) for places on a floor plan, `token_count`, [`version`](https://viljami.github.io/edgewit/guides/mappings/#version-numbers) for version numbers, `constant_keyword`, [`search_as_you_type`](https://viljami.github.io/edgewit/guides/search-as-you-type/) for search boxes, [`rank_feature`](https://viljami.github.io/edgewit/guides/mappings/#numbers-to-rank-by) for clicks and other signals, [`join`](https://viljami.github.io/edgewit/guides/parents-and-children/) for parents and children, [`percolator`](https://viljami.github.io/edgewit/guides/saved-searches/) for saved searches, [ranges](https://viljami.github.io/edgewit/guides/mappings/#opening-hours-bookings-and-other-ranges) such as `date_range` for bookings, pipelines with 45 processors such as `grok`, among them [`script`, and an `if` on each](https://viljami.github.io/edgewit/guides/ingestion/#scripts-and-conditions) (35.1.0), and one that
  splits a document into many.
- **Metrics straight from devices:** `/_otlp/v1/metrics` takes what an OpenTelemetry SDK or Collector sends, and
  `/_prometheus/api/v1/write` what a Prometheus does (10.0.0), with nothing in between.
- **Index management:** aliases, also of data streams (8.1.0), indices that [move into a data stream](https://viljami.github.io/edgewit/guides/ingestion/#move-an-index-into-a-stream) (25.5.0), templates and [what they would give an index](https://viljami.github.io/edgewit/guides/index-templates/#try-it-first) (19.1.0), data streams (6.1.0), rollover, Index State Management with a disk budget and actions that shrink, roll up, swap aliases and tell a channel (23.1.0), also when a policy fails (23.4.0), and [a history of every step](https://viljami.github.io/edgewit/guides/ingestion/#see-what-a-policy-did) (30.2.0), [rollups](https://viljami.github.io/edgewit/guides/rollups/) that keep old measurements in less space, by month and in your time zone (25.0.0), with [distinct counts](https://viljami.github.io/edgewit/guides/rollups/#count-each-visitor-once) (25.1.0), [transforms](https://viljami.github.io/edgewit/guides/transforms/) that keep a summary for each group of documents, and data retention.
- **Clusters:** an elected manager (Raft), replicas with failover, nodes that only search, disk watermarks, zones, rolling upgrades, nodes that [give their primaries away](https://viljami.github.io/edgewit/guides/clustering/#replace-nodes) before you stop them (25.11.0), [primaries spread evenly](https://viljami.github.io/edgewit/guides/clustering/#spread-the-primaries) (30.1.0), and search
  and replication across clusters.
- **Shards in object storage:** a write is acknowledged once S3, Azure, Google Cloud or a shared directory holds it, and
  the shards of a lost node come back from there (7.13.0). Such an index can
  [move to cheaper nodes](https://viljami.github.io/edgewit/guides/clustering/#old-indices-on-cheaper-nodes) when it gets old, and stay writable (vNEXT).
- **Backups:** incremental snapshots to a directory, S3, Azure or Google Cloud, on a schedule, at a speed you set. Old ones can be searched
  where they are, without restoring them (7.13.0).
- **Security, on by default:** HTTPS, users, roles, sign-in with OpenID Connect, SAML, JSON Web Tokens, LDAP or Active Directory, Kerberos, a client certificate, a proxy, anonymous access where you allow it, document- and field-level security,
  field masking, API keys, ten-minute tokens for services that act for a user, new certificates and sign-in settings without a restart, a list of the only requests that are answered, [indices that only grow or are for a few](https://viljami.github.io/edgewit/guides/locked-indices/) (39.1.0), lists of revoked certificates (39.2.0), audit logs and Dashboards tenants, with the REST API of OpenSearch's security plugin.
- **[Alerting](https://viljami.github.io/edgewit/guides/alerting/):** monitors that search on a schedule and tell you when something is wrong, about each
  document that matches a rule, only when several of them agree (23.5.0), or by a [PPL query](https://viljami.github.io/edgewit/guides/alerting/#ask-with-ppl) (30.2.0), with the API of OpenSearch's plugin. Each team can have its own (28.5.0), and [its own policies, jobs and channels](https://viljami.github.io/edgewit/guides/users-and-roles/#keep-teams-apart) too (28.5.0).
- **[Security analytics](https://viljami.github.io/edgewit/guides/security-analytics/):** detectors hold every new log line against
  [Sigma](https://sigmahq.io/) rules, tell you about failed sign-ins and worse, and put together what belongs together, with the API of OpenSearch's plugin (25.10.0).
- **[Notifications](https://viljami.github.io/edgewit/guides/notifications/):** messages to Slack, Microsoft Teams, Amazon Chime, webhooks and email, with the API
  of OpenSearch's plugin (10.0.0).
- **[Anomaly detection](https://viljami.github.io/edgewit/guides/anomaly-detection/):** detectors learn what is usual in your measurements and
  say what is not, with the API of OpenSearch's plugin (23.0.0).
- **[Forecasting](https://viljami.github.io/edgewit/guides/forecasting/):** forecasters say what comes next, and how sure that is, for each machine or
  meter by itself, with the API of OpenSearch's plugin (38.0.0).
- **[Models over the network](https://viljami.github.io/edgewit/guides/models/):** connectors to OpenAI, Cohere, Amazon Bedrock, or a model server of your own,
  with the API of OpenSearch's ML Commons plugin (22.0.0), how often they are called and how long that takes, limits for each
  user, and answers that come bit by bit (25.12.0).
- **[Search by meaning](https://viljami.github.io/edgewit/guides/semantic-search/):** Edgewit has a model make the vectors of documents and questions, with
  `text_embedding`, `text_chunking` and the `neural` query (22.7.0), or a field of the type `semantic` does all of it (37.7.0). `text_image_embedding` adds pictures (38.1.0).
- **[Rank with a model](https://viljami.github.io/edgewit/guides/reranking/):** the `rerank` processor has a model put the best hits first (22.7.0).
- **[Learning to rank](https://viljami.github.io/edgewit/guides/learning-to-rank/):** a small model that you train with XGBoost or RankLib orders
  the hits, with the `_ltr` API and the `sltr` query of OpenSearch's plugin (23.2.0).
- **[Know whether search got better](https://viljami.github.io/edgewit/guides/search-experiments/):** keep what people search and click, make ratings
  of it, and run experiments that compare two searches, with OpenSearch's User Behavior Insights and Search Relevance Workbench (23.3.0).
- **[Search by words that a model finds](https://viljami.github.io/edgewit/guides/sparse-search/):** `neural_sparse` finds texts with other words for
  the same thing, and shows which words matched (22.9.0), in `rank_features` and `sparse_vector` fields (38.1.0).
- **[Ask a model anything](https://viljami.github.io/edgewit/guides/ask-a-model/):** the `ml_inference` processors send documents, searches and hits to any
  model, to tag, translate, rewrite or sum up (22.10.0).
- **[Answers from your documents](https://viljami.github.io/edgewit/guides/answers-from-documents/):** a language model answers a question out of
  the hits, says which ones, and remembers the conversation (23.5.0).
- **[Agents](https://viljami.github.io/edgewit/guides/agents/):** a language model looks at your indices, searches as often as it needs to, or
  plans the steps first, and answers, with the rights of the user who asks (23.5.0).
- **[Memory for agents](https://viljami.github.io/edgewit/guides/agent-memory/):** a language model keeps the facts out of what is said, changes
  them when they change, and finds them again by what they mean (23.5.0). Old ones run out by rules (23.7.0).
- **[Set up in one go](https://viljami.github.io/edgewit/guides/set-up-in-one-go/):** one template makes a connector, a model, a pipeline and an index in
  order, as OpenSearch's Flow Framework does, and takes them away again. 16 ready ones are there (25.12.0).
- **[MCP server](https://viljami.github.io/edgewit/guides/mcp-server/):** Claude, an editor or any other assistant that speaks the Model Context
  Protocol uses your searches as tools (23.5.0). A search takes a question, and an agent writes the query (37.4.0).
- **[Learn from your numbers](https://viljami.github.io/edgewit/guides/learn-from-rows/):** k-means, regressions and random cut forests learn from the
  documents that a search finds, also inside a PPL query, and name the groups behind a change (34.1.0).
- **[Models inside Edgewit](https://viljami.github.io/edgewit/guides/models-inside-edgewit/):** small models for embeddings, rankings and words run on the machine itself, without a
  network or a GPU (22.7.0).
- **Encryption on disk:** with a key file, everything in the data directory is encrypted, so a stolen device shows nothing
  (7.14.0). A second key encrypts snapshots, which come back on any device that has it (8.2.0).
- **Limits that protect the node:** searches, writes and request bodies that would take too much memory together get OpenSearch's 429, from
  the node a client asks and from the nodes that hold the shards, and a search stops at its `timeout`.
  [Running searches](https://viljami.github.io/edgewit/guides/slow-searches/#stop-a-search) are listed with what they used, and you can stop them (25.13.0).
  A node whose processors or disk are busy can [refuse new searches and writes](https://viljami.github.io/edgewit/guides/sharing-a-node/#refuse-new-work-when-the-node-is-busy) (28.4.0).
- **Tools:** Grafana's OpenSearch data source and OpenSearch Dashboards work, and CI tests both. Prometheus reads
  `/_prometheus/metrics`.
- **[Prometheus in PPL](https://viljami.github.io/edgewit/guides/prometheus-in-ppl/):** a query reads the metrics of a Prometheus server beside your
  documents, also in a `join`, and hands on PromQL (39.0.0).
- **A change feed:** `GET /_edgewit/{index}/_changes` lists every change since a cursor, so another system can keep a copy
  of an index. A read can wait for the next change, and document- and field-level security apply (8.2.0).
- **Moving from OpenSearch:** `_reindex` with `source.remote` copies indices from a running OpenSearch over HTTP (6.2.0),
  and OpenSearch's own `_reindex` copies them back (7.4.0).
- **Edge to OpenSearch:** a rule, `PUT /_edgewit/_forward/{name}`, copies an index to a central OpenSearch: every create,
  update and delete, through outages, restarts and failovers (6.1.0).

In the [benchmark](https://viljami.github.io/edgewit/reference/benchmarks/), on 2.7 million log lines, Edgewit is
measured beside OpenSearch and Quickwit: memory, disk, ingest and 21 searches. [Three engines, three rounds](https://viljami.github.io/edgewit/blog/three-engines-three-rounds/)
is the newest comparison (29.0.1).

Already on OpenSearch? [Can you adopt Edgewit?](https://viljami.github.io/edgewit/getting-started/adopting/) says which jobs
it can take today. What Edgewit leaves out, and where it differs on purpose, is on the
[compatibility page](https://viljami.github.io/edgewit/reference/compatibility/).

## Quick start

```sh
export EDGEWIT_PASSWORD='changeme-Correct-Horse-7'   # pick your own strong password
docker run -d --name edgewit -p 9200:9200 -v edgewit-data:/data \
  -e OPENSEARCH_INITIAL_ADMIN_PASSWORD="$EDGEWIT_PASSWORD" ghcr.io/viljami/edgewit:latest
curl -u "admin:$EDGEWIT_PASSWORD" localhost:9200
```

Then follow the [quick start](https://viljami.github.io/edgewit/getting-started/quick-start/), or see
[installation](https://viljami.github.io/edgewit/getting-started/installation/) to build from source.

What each version brought is on the [releases page](https://viljami.github.io/edgewit/project/releases/); every change is
in [`CHANGELOG.md`](CHANGELOG.md). `latest` is the newest release, `main` the newest build of
`main`.

## Building from source

Needs Rust (the version in `rust-toolchain.toml`) and, for the image and end-to-end tests, Docker.

```sh
make lint test   # fmt, clippy pedantic, the 500-line limit, unit tests
make mutants     # breaks the code you changed and lists the breaks no test notices
make image       # the container image
make e2e         # end-to-end tests against the image
make oracle      # the compatibility tests against a real OpenSearch
```

## Repository layout

| Path | What |
|---|---|
| `crates/edgewit-core` | The library: indices, durable writes, search, aggregations. No HTTP |
| `crates/edgewit` | The server: the OpenSearch HTTP API, configuration and security |
| `crates/edgewit-cluster` | Cluster state, shard allocation and Raft |
| `crates/edgewit-security` | Users, roles and permissions as OpenSearch's security plugin has them |
| `crates/edgewit-alerting`, `crates/edgewit-notifications` | Monitors and alerts, and the messages that tell about them |
| `crates/edgewit-siem`, `crates/edgewit-sigma` | Security analytics: detectors, the Sigma rules they hold documents against, and which findings belong together |
| `crates/edgewit-detector`, `crates/edgewit-forest` | Anomaly detection and forecasting |
| `crates/edgewit-transform` | Index transforms |
| `crates/edgewit-ml`, `crates/edgewit-encoder` | Connectors to models, and models that run inside Edgewit |
| `crates/edgewit-expression` | Formulas in scripts |
| `crates/edgewit-bitmap` | Sets of numbers as Roaring bitmaps |
| `crates/edgewit-painless` | The script language of OpenSearch |
| `crates/edgewit-learn` | Algorithms that learn from rows of numbers |
| `crates/edgewit-agents`, `crates/edgewit-agent-memory` | Agents, and what they remember |
| `crates/edgewit-flow` | Templates that set up models, pipelines and indices |
| `crates/edgewit-datasource` | Prometheus servers as data sources: PromQL and answers |
| `crates/edgewit-neural-stats` | What neural search counts, and how it is shown |
| `crates/edgewit-ltr`, `crates/edgewit-relevance` | Learning to rank, and measuring search quality |
| `crates/edgewit-workload` | Groups of searches, what each may use, the rules that put searches in them, and which searches a busy node stops |
| `crates/edgewit-find` | Searches over a few documents in memory, such as monitors and models |
| `crates/edgewit-objectstore` | Snapshot repositories in S3, Azure and Google Cloud |
| `crates/edgewit-metrics` | Reads OpenTelemetry and Prometheus metrics, one document for each data point |
| `crates/edgewit-hunspell` | Reads Hunspell dictionaries and finds the stems of a word in them |
| `crates/edgewit-wordpiece` | Cuts words into pieces as BERT does |
| `crates/edgewit-crypto` | The TLS provider |
| `crates/edgewit-sidecar` | Example: NATS JetStream and Apache Iggy into `_bulk` |
| `crates/edgewit-e2e` | Compatibility and end-to-end tests, run against OpenSearch and Edgewit |
| `crates/edgewit-testkit-*` | Helpers for tests, never shipped |
| `crates/edgewit-bench`, `bench/cluster` | Memory and comparison benchmarks, also on a cluster ([`docs/benchmarks.md`](docs/benchmarks.md)) |
| `docs/spec.md` | What Edgewit builds |
| `docs/architecture.md`, `docs/adr/` | How the code is laid out, and why |
| `docs/workflow.md` | How it is built: an agent workflow with role boundaries and CI gates |
| `site/` | The website ([`site/README.md`](site/README.md)) |

## Contributing

Questions and ideas go to [GitHub Discussions](https://github.com/viljami/edgewit/discussions), bugs to
[issues](https://github.com/viljami/edgewit/issues). Please report security issues privately, as
[`SECURITY.md`](SECURITY.md) says. See
[contributing](https://viljami.github.io/edgewit/project/contributing/) and the
[roadmap](https://viljami.github.io/edgewit/project/roadmap/).

## License

[MIT](LICENSE)
