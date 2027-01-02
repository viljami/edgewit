# Changelog

All notable changes to Edgewit are listed here. [release-plz](https://release-plz.dev) writes this file in the
release PR (`docs/workflow.md`, "Versions"), from the commits since the previous release.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [39.2.1](https://github.com/viljami/edgewit/compare/v39.2.0...v39.2.1) - 2027-01-02

### Fixed

- a prefix, wildcard, regexp or fuzzy query of an object field finds nothing
- rare Painless answers are OpenSearch's
- ZoneOffset.of refuses an id in OpenSearch's words

## [39.2.0](https://github.com/viljami/edgewit/compare/v39.1.0...v39.2.0) - 2027-01-02

### Added

- switched-off requests, audited items of a bulk and revoked certificates ([#986](https://github.com/viljami/edgewit/pull/986))

### Fixed

- cap regression _train epochs to stop an ordinary-user CPU DoS

## [39.1.0](https://github.com/viljami/edgewit/compare/v39.0.0...v39.1.0) - 2027-01-02

### Added

- indices that only grow or are for a few, and acting as another user

### Fixed

- know the settings of security while it is off

## [39.0.0](https://github.com/viljami/edgewit/compare/v38.1.0...v39.0.0) - 2027-01-02

### Added

- [**breaking**] metrics of Prometheus in PPL, and PromQL through Edgewit

## [38.1.0](https://github.com/viljami/edgewit/compare/v38.0.0...v38.1.0) - 2027-01-02

### Added

- sparse_vector fields, token numbers and text_image_embedding

## [38.0.0](https://github.com/viljami/edgewit/compare/v37.7.0...v38.0.0) - 2027-01-02

### Added

- [**breaking**] forecasting, OpenSearch's _plugins/_forecast

## [37.7.0](https://github.com/viljami/edgewit/compare/v37.6.0...v37.7.0) - 2027-01-02

### Added

- semantic fields embed their own text

## [37.6.0](https://github.com/viljami/edgewit/compare/v37.5.0...v37.6.0) - 2027-01-02

### Added

- explanations name every clause

## [37.5.0](https://github.com/viljami/edgewit/compare/v37.4.0...v37.5.0) - 2027-01-02

### Added

- the common query, explained inner hits, and samples of nested objects

## [37.4.0](https://github.com/viljami/edgewit/compare/v37.3.0...v37.4.0) - 2027-01-02

### Added

- a search takes a question, and an agent writes the query

## [37.3.0](https://github.com/viljami/edgewit/compare/v37.2.0...v37.3.0) - 2026-12-31

### Added

- search pipelines, ingest pipelines and scripts that say what they did

## [37.2.0](https://github.com/viljami/edgewit/compare/v37.1.0...v37.2.0) - 2026-12-30

### Added

- bitmap filters, template queries and derived fields ([#958](https://github.com/viljami/edgewit/pull/958))

## [37.1.0](https://github.com/viljami/edgewit/compare/v37.0.0...v37.1.0) - 2026-12-30

### Added

- moving averages that foretell buckets

## [37.0.0](https://github.com/viljami/edgewit/compare/v36.3.0...v37.0.0) - 2026-12-30

### Added

- [**breaking**] scripts everywhere: search pipelines, transforms, learning to rank, monitors, and the language expression ([#953](https://github.com/viljami/edgewit/pull/953))

## [36.3.0](https://github.com/viljami/edgewit/compare/v36.2.2...v36.3.0) - 2026-12-30

### Added

- scripts for similarities, token filters and intervals

## [36.2.2](https://github.com/viljami/edgewit/compare/v36.2.1...v36.2.2) - 2026-12-30

### Fixed

- hold the limits of scripts for a whole search

## [36.2.1](https://github.com/viljami/edgewit/compare/v36.2.0...v36.2.1) - 2026-12-30

### Fixed

- refuse token filters that name themselves

## [36.2.0](https://github.com/viljami/edgewit/compare/v36.1.0...v36.2.0) - 2026-12-30

### Added

- scripts in aggregations

## [36.1.0](https://github.com/viljami/edgewit/compare/v36.0.0...v36.1.0) - 2026-12-30

### Added

- scripts in searches (Painless queries, scores, sorts and fields)

## [36.0.0](https://github.com/viljami/edgewit/compare/v35.1.0...v36.0.0) - 2026-12-30

### Fixed

- [**breaking**] a sidecar cannot take the name of an API that Edgewit serves

## [35.1.0](https://github.com/viljami/edgewit/compare/v35.0.0...v35.1.0) - 2026-12-30

### Added

- read documents from a Kafka topic or an Amazon Kinesis stream
- scripts in ingest pipelines (the script processor and if) ([#939](https://github.com/viljami/edgewit/pull/939))
- scripts change documents (Painless in updates and copies)

### Fixed

- a script counts its memory before it takes it ([#942](https://github.com/viljami/edgewit/pull/942))

## [35.0.0](https://github.com/viljami/edgewit/compare/v34.1.0...v35.0.0) - 2026-12-30

### Added

- [**breaking**] PPL searches for the words beside its source, and has explain and rest

### Fixed

- the last source= of a PPL search names its indices

## [34.1.0](https://github.com/viljami/edgewit/compare/v34.0.0...v34.1.0) - 2026-12-30

### Added

- algorithms that learn from rows, in the API and in PPL

## [34.0.0](https://github.com/viljami/edgewit/compare/v33.2.0...v34.0.0) - 2026-12-29

### Added

- a node is emptied by several copies at once ([#929](https://github.com/viljami/edgewit/pull/929))

### Fixed

- [**breaking**] by-query and reindex jobs take the documents their search means ([#924](https://github.com/viljami/edgewit/pull/924))

## [33.2.0](https://github.com/viljami/edgewit/compare/v33.1.0...v33.2.0) - 2026-12-29

### Added

- name the indices of a request in a parameter
- benchmark a cluster on a corpus of any size

## [33.1.0](https://github.com/viljami/edgewit/compare/v33.0.1...v33.1.0) - 2026-12-29

### Added

- a node whose disk fails leaves the cluster
- name the nodes that may join

### Changed

- a smaller heap, and a refused request takes no other with it ([#921](https://github.com/viljami/edgewit/pull/921))
- read copies of a shard as they are sent

### Fixed

- a replica that missed a commit looks for it

## [33.0.1](https://github.com/viljami/edgewit/compare/v33.0.0...v33.0.1) - 2026-12-29

### Changed

- build the API reference only when it is asked for
- searches share work

### Fixed

- a statement without any time ends at once

## [33.0.0](https://github.com/viljami/edgewit/compare/v32.0.0...v33.0.0) - 2026-12-29

### Added

- [**breaking**] limits that act by themselves, and updates through ingest pipelines

## [32.0.0](https://github.com/viljami/edgewit/compare/v31.0.0...v32.0.0) - 2026-12-29

### Added

- [**breaking**] copies of shards that spare the cluster, repositories that keep to their settings
- a request cache, and copies that wait for their remote

## [31.0.0](https://github.com/viljami/edgewit/compare/v30.3.0...v31.0.0) - 2026-12-29

### Added

- [**breaking**] monitors that watch other clusters, and the counters of every shard

## [30.3.0](https://github.com/viljami/edgewit/compare/v30.2.1...v30.3.0) - 2026-12-29

### Added

- histories of alerting that roll over as in OpenSearch

## [30.2.0](https://github.com/viljami/edgewit/compare/v30.1.0...v30.2.0) - 2026-12-29

### Added

- monitors that ask with PPL, and a history of what index policies did

## [30.1.0](https://github.com/viljami/edgewit/compare/v30.0.1...v30.1.0) - 2026-12-29

### Added

- a limit for all that a node has in memory, and settings for how shards are spread ([#898](https://github.com/viljami/edgewit/pull/898))

## [30.0.1](https://github.com/viljami/edgewit/compare/v30.0.0...v30.0.1) - 2026-12-28

### Fixed

- reject invalid UTF-8 in a bulk document source per item

## [30.0.0](https://github.com/viljami/edgewit/compare/v29.0.1...v30.0.0) - 2026-12-28

### Added

- *(logging)* [**breaking**] a request is followed by its name, and the log changes while a node runs
- similar searches count together, and the top ones are kept for days

## [29.0.1](https://github.com/viljami/edgewit/compare/v29.0.0...v29.0.1) - 2026-12-28

### Fixed

- loading and searching are fast again

## [29.0.0](https://github.com/viljami/edgewit/compare/v28.5.1...v29.0.0) - 2026-12-28

### Fixed

- *(security)* [**breaking**] two permissions have OpenSearch's names, and OpenSearch's answers test the rest ([#880](https://github.com/viljami/edgewit/pull/880))

## [28.5.1](https://github.com/viljami/edgewit/compare/v28.5.0...v28.5.1) - 2026-12-28

### Fixed

- *(index)* refuse a document source that is not valid UTF-8

## [28.5.0](https://github.com/viljami/edgewit/compare/v28.4.1...v28.5.0) - 2026-12-28

### Added

- teams that see only their own monitors, policies, jobs and channels

## [28.4.1](https://github.com/viljami/edgewit/compare/v28.4.0...v28.4.1) - 2026-12-28

### Fixed

- refuse a regular expression too complex to determinize

## [28.4.0](https://github.com/viljami/edgewit/compare/v28.3.0...v28.4.0) - 2026-12-28

### Added

- admission control refuses new work on a busy node

### Fixed

- *(search)* errors of a named document name its index, and a closed one is a 400
- *(health)* red until recovery ends, also without an index
- *(core)* read numbers to their last digit in every build
- cap gsub ingest output at 64 MiB to stop memory amplification

## [28.3.0](https://github.com/viljami/edgewit/compare/v28.2.0...v28.3.0) - 2026-12-28

### Added

- *(search)* search backpressure

## [28.2.0](https://github.com/viljami/edgewit/compare/v28.1.0...v28.2.0) - 2026-12-28

### Added

- *(settings)* 24 settings of alerting, index policies, rollups and notifications

## [28.1.0](https://github.com/viljami/edgewit/compare/v28.0.0...v28.1.0) - 2026-12-28

### Added

- *(ppl)* searches in brackets in conditions

## [28.0.0](https://github.com/viljami/edgewit/compare/v27.0.0...v28.0.0) - 2026-12-28

### Added

- *(settings)* [**breaking**] 39 cluster settings that limit requests, SQL and PPL

## [27.0.0](https://github.com/viljami/edgewit/compare/v26.1.1...v27.0.0) - 2026-12-28

### Added

- *(api)* [**breaking**] URL parameters are taken and refused as OpenSearch does

## [26.1.1](https://github.com/viljami/edgewit/compare/v26.1.0...v26.1.1) - 2026-12-28

### Fixed

- a replica that indexed writes itself takes its primary's segments
- a server that stops no longer crashes when a scheduler was about to run

## [26.1.0](https://github.com/viljami/edgewit/compare/v26.0.1...v26.1.0) - 2026-12-28

### Added

- *(ppl)* commands that make rows and values
- *(sql)* window functions, and columns beside SELECT *
- *(ppl)* patterns and graphlookup

## [26.0.0](https://github.com/viljami/edgewit/compare/v25.13.0...v26.0.0) - 2026-12-28

### Added

- *(ppl)* [**breaking**] charts, lists and every value of a field
- *(ppl)* [**breaking**] functions of lists, JSON and text

## [25.13.0](https://github.com/viljami/edgewit/compare/v25.12.1...v25.13.0) - 2026-12-28

### Added

- see and stop searches while they run ([#839](https://github.com/viljami/edgewit/pull/839))

## [25.12.1](https://github.com/viljami/edgewit/compare/v25.12.0...v25.12.1) - 2026-12-28

### Other

- edgewit-flow and edgewit-neural-stats take the workspace version

## [25.12.0](https://github.com/viljami/edgewit/compare/v25.11.1...v25.12.0) - 2026-12-28

### Added

- templates that set up models, pipelines and indices in one go
- limits on how often models are called, uploads in chunks, and answers bit by bit
- statistics of neural search, and of learning to rank on every node
- statistics and profiles of models, and sessions that begin on their own

### Changed

- *(security)* the permissions of _cat are a module of their own
- *(security)* the permissions of machine learning are a module of their own

## [25.11.0](https://github.com/viljami/edgewit/compare/v25.10.0...v25.11.0) - 2026-12-28

### Added

- PPL joins and full-text search, a bulk request that stays open, and drained nodes ([#823](https://github.com/viljami/edgewit/pull/823))

## [25.10.0](https://github.com/viljami/edgewit/compare/v25.9.0...v25.10.0) - 2026-12-27

### Added

- the rest of the security API, and security analytics ([#829](https://github.com/viljami/edgewit/pull/829))

## [25.9.0](https://github.com/viljami/edgewit/compare/v25.8.0...v25.9.0) - 2026-12-27

### Added

- train vector models and name them in fields ([#826](https://github.com/viljami/edgewit/pull/826))

### Changed

- the settings of the top searches have one place for their defaults

### Other

- edgewit-workload has the version of the others

## [25.8.0](https://github.com/viljami/edgewit/compare/v25.7.0...v25.8.0) - 2026-12-27

### Added

- list the searches that took longest or used most
- rules that put searches in workload groups
- groups of searches with limits on processors, memory and searches at once

## [25.7.0](https://github.com/viljami/edgewit/compare/v25.6.0...v25.7.0) - 2026-12-27

### Added

- upload GeoJSON files and find where IP addresses are

## [25.6.0](https://github.com/viljami/edgewit/compare/v25.5.0...v25.6.0) - 2026-12-27

### Added

- explanations, counts and settings of SQL and PPL

## [25.5.0](https://github.com/viljami/edgewit/compare/v25.4.0...v25.5.0) - 2026-12-27

### Added

- indices that move between data streams, and counts for operators

## [25.4.0](https://github.com/viljami/edgewit/compare/v25.3.0...v25.4.0) - 2026-12-27

### Added

- tokens on behalf of users, service accounts and renewed certificates
- node usage, hot threads, paged lists and saved notebooks

## [25.3.0](https://github.com/viljami/edgewit/compare/v25.2.0...v25.3.0) - 2026-12-27

### Added

- slow bulk jobs down to requests_per_second

## [25.2.0](https://github.com/viljami/edgewit/compare/v25.1.0...v25.2.0) - 2026-12-27

### Added

- answer the other forms of alias, flush and ISM requests

## [25.1.0](https://github.com/viljami/edgewit/compare/v25.0.0...v25.1.0) - 2026-12-27

### Added

- distinct counts in rollup jobs, and the field type hll ([#806](https://github.com/viljami/edgewit/pull/806))

## [25.0.0](https://github.com/viljami/edgewit/compare/v24.1.0...v25.0.0) - 2026-12-27

### Added

- [**breaking**] rollup jobs by cron, month and time zone, searched on every node

## [24.1.0](https://github.com/viljami/edgewit/compare/v24.0.0...v24.1.0) - 2026-12-27

### Added

- version fields, matrix_stats and rollover groups

## [24.0.0](https://github.com/viljami/edgewit/compare/v23.10.0...v24.0.0) - 2026-12-27

### Added

- [**breaking**] stored fields, very large numbers in aggregations, refusals of 24.0

## [23.10.0](https://github.com/viljami/edgewit/compare/v23.9.0...v23.10.0) - 2026-12-27

### Added

- _source in mappings, hidden aliases

### Changed

- whether a pattern reaches inside a field, in two conditions

## [23.9.0](https://github.com/viljami/edgewit/compare/v23.8.0...v23.9.0) - 2026-12-27

### Added

- every node forgets its sign-ins on request, and the sign-in configuration is shown
- answers without forbidden indices, and vectors read into memory before the first search

### Fixed

- Dashboards learns that forbidden indices are left out
- exclusions in index names leave indices out, and /_all needs a permission

## [23.8.0](https://github.com/viljami/edgewit/compare/v23.7.0...v23.8.0) - 2026-12-27

### Added

- the best objects of a bucket, faster searches for many words, and searches that are cancelled when they take too long ([#790](https://github.com/viljami/edgewit/pull/790))

## [23.7.0](https://github.com/viljami/edgewit/compare/v23.6.0...v23.7.0) - 2026-12-27

### Added

- memories of agents run out by rules

## [23.6.0](https://github.com/viljami/edgewit/compare/v23.5.0...v23.6.0) - 2026-12-26

### Added

- hdr percentiles, and shapes on a grid

### Other

- update Cargo.lock dependencies
- the crates of agents have the version of the others

## [23.5.0](https://github.com/viljami/edgewit/compare/v23.4.0...v23.5.0) - 2026-12-26

### Added

- alerts about single documents, monitors made of monitors, and comments on alerts ([#783](https://github.com/viljami/edgewit/pull/783))
- memory containers, the memory of agents
- agents, agents that plan, and an MCP server
- answers from documents, and conversations

### Other

- edgewit-relevance has the version of the others

## [23.4.0](https://github.com/viljami/edgewit/compare/v23.3.0...v23.4.0) - 2026-12-26

### Added

- index policies change under way, and an index says which of its copies are placed ([#776](https://github.com/viljami/edgewit/pull/776))

## [23.3.0](https://github.com/viljami/edgewit/compare/v23.2.0...v23.3.0) - 2026-12-26

### Added

- measuring search quality

## [23.2.0](https://github.com/viljami/edgewit/compare/v23.1.0...v23.2.0) - 2026-12-26

### Added

- learning to rank

### Fixed

- a search of detector results reads no other index

## [23.1.0](https://github.com/viljami/edgewit/compare/v23.0.0...v23.1.0) - 2026-12-26

### Added

- index policies shrink, summarize, move and tell

### Fixed

- rollup jobs without metrics stay valid outside policies

## [23.0.0](https://github.com/viljami/edgewit/compare/v22.11.0...v23.0.0) - 2026-12-26

### Added

- anomaly detection
- [**breaking**] read search bodies, versions and dates as OpenSearch does

### Fixed

- a search of detector results cannot read other indices

## [22.11.0](https://github.com/viljami/edgewit/compare/v22.10.0...v22.11.0) - 2026-12-26

### Added

- _field_caps with index_filter, and scores as OpenSearch shows them ([#762](https://github.com/viljami/edgewit/pull/762))

## [22.10.0](https://github.com/viljami/edgewit/compare/v22.9.0...v22.10.0) - 2026-12-26

### Added

- `ml_inference` processors for documents, searches and answers

## [22.9.0](https://github.com/viljami/edgewit/compare/v22.8.0...v22.9.0) - 2026-12-26

### Added

- sparse search with `neural_sparse`, `sparse_encoding` and sparse models inside Edgewit

### Other

- edgewit-encoder counts towards releases, edgewit-wordpiece not yet

## [22.8.0](https://github.com/viljami/edgewit/compare/v22.7.0...v22.8.0) - 2026-12-26

### Added

- places on a flat map, hexagon buckets and GeoJSON features ([#756](https://github.com/viljami/edgewit/pull/756))

## [22.7.0](https://github.com/viljami/edgewit/compare/v22.6.0...v22.7.0) - 2026-12-26

### Added

- rerank hits with a model or by a number
- small embedding models run inside Edgewit
- search by meaning, with vectors that a model makes

### Fixed

- encryption on disk also covers what plugins had stored before

### Other

- edgewit-find and edgewit-ml count towards releases
- edgewit-transform counts towards releases

## [22.6.0](https://github.com/viljami/edgewit/compare/v22.5.0...v22.6.0) - 2026-12-26

### Added

- routing made from a field, so that documents and searches meet on one shard

## [22.5.0](https://github.com/viljami/edgewit/compare/v22.4.0...v22.5.0) - 2026-12-26

### Added

- index transforms ([#747](https://github.com/viljami/edgewit/pull/747))
- hybrid queries join words and meaning in one ranking ([#745](https://github.com/viljami/edgewit/pull/745))

## [22.4.0](https://github.com/viljami/edgewit/compare/v22.3.0...v22.4.0) - 2026-12-26

### Added

- users who sign in with a Kerberos ticket
- users whom a client certificate signs in
- users whom a proxy signs in

### Changed

- a folded constant needs no second remainder

## [22.3.0](https://github.com/viljami/edgewit/compare/v22.2.0...v22.3.0) - 2026-12-26

### Added

- asynchronous search

## [22.2.0](https://github.com/viljami/edgewit/compare/v22.1.0...v22.2.0) - 2026-12-26

### Added

- _source in _update and _bulk shows the document

## [22.1.0](https://github.com/viljami/edgewit/compare/v22.0.0...v22.1.0) - 2026-12-26

### Added

- subqueries in the conditions and columns of SQL
- JOIN in SQL, and a SELECT from a SELECT

## [22.0.0](https://github.com/viljami/edgewit/compare/v21.1.0...v22.0.0) - 2026-12-26

### Added

- connectors and models over the network
- [**breaking**] highlight shows whole sentences, and its options work

## [21.1.0](https://github.com/viljami/edgewit/compare/v21.0.0...v21.1.0) - 2026-12-26

### Added

- SQL's and PPL's groups count towards the memory limit of searches
- requests without credentials, where config.yml allows them

## [21.0.0](https://github.com/viljami/edgewit/compare/v20.3.0...v21.0.0) - 2026-12-26

### Added

- [**breaking**] parameters that passed without effect work or are refused

### Fixed

- two first writes at once no longer refuse one of them

## [20.3.0](https://github.com/viljami/edgewit/compare/v20.2.1...v20.3.0) - 2026-12-26

### Added

- percolator queries on unmapped fields as text

### Changed

- a terms with many values collects what is inside for the shown buckets alone

## [20.2.1](https://github.com/viljami/edgewit/compare/v20.2.0...v20.2.1) - 2026-12-26

### Changed

- a terms inside another aggregation counts first
- wide joins by counting, and matches with one score counted in blocks

### Fixed

- objects inside children and parent are read once for all buckets
- queries inside children and parent see the documents of every bucket

## [20.2.0](https://github.com/viljami/edgewit/compare/v20.1.1...v20.2.0) - 2026-12-26

### Added

- index settings that say how an index is asked

## [20.1.1](https://github.com/viljami/edgewit/compare/v20.1.0...v20.1.1) - 2026-12-26

### Fixed

- a has_parent that many parents match finds their children only

## [20.1.0](https://github.com/viljami/edgewit/compare/v20.0.0...v20.1.0) - 2026-12-26

### Added

- slow logs of searches and writes, and 62 storage settings

## [20.0.0](https://github.com/viljami/edgewit/compare/v19.19.0...v20.0.0) - 2026-12-26

### Added

- [**breaking**] refuse the queries, templates and mappings that OpenSearch refuses

### Fixed

- places of errors, and boxes out of range that are not checked

## [19.19.0](https://github.com/viljami/edgewit/compare/v19.18.0...v19.19.0) - 2026-12-25

### Added

- refused queries name every cause in OpenSearch's words

## [19.18.0](https://github.com/viljami/edgewit/compare/v19.17.0...v19.18.0) - 2026-12-25

### Added

- nested aggregations filter by words and inner objects from columns

## [19.17.0](https://github.com/viljami/edgewit/compare/v19.16.0...v19.17.0) - 2026-12-25

### Added

- objects in nested objects answered from columns

### Fixed

- searches on nested objects by a role with a document query read columns

## [19.16.0](https://github.com/viljami/edgewit/compare/v19.15.0...v19.16.0) - 2026-12-25

### Added

- function_score, boosting and patterns on text from the columns and positions of nested objects
- patterns and query_string on the columns of nested objects
- nested queries on the columns of objects

## [19.15.0](https://github.com/viljami/edgewit/compare/v19.14.0...v19.15.0) - 2026-12-25

### Added

- nested aggregations on columns

## [19.14.0](https://github.com/viljami/edgewit/compare/v19.13.1...v19.14.0) - 2026-12-25

### Added

- text in nested objects scores as in OpenSearch on large shards

## [19.13.1](https://github.com/viljami/edgewit/compare/v19.13.0...v19.13.1) - 2026-12-25

### Changed

- wide searches over parents and children join by number

## [19.13.0](https://github.com/viljami/edgewit/compare/v19.12.0...v19.13.0) - 2026-12-25

### Added

- words in nested objects are found by position

## [19.12.0](https://github.com/viljami/edgewit/compare/v19.11.0...v19.12.0) - 2026-12-25

### Added

- index.sort, an index that keeps its documents in order

## [19.11.0](https://github.com/viljami/edgewit/compare/v19.10.0...v19.11.0) - 2026-12-25

### Added

- index.similarity, your own formula for scores

## [19.10.0](https://github.com/viljami/edgewit/compare/v19.9.0...v19.10.0) - 2026-12-25

### Added

- each way through a text as one token
- words that count more than once, and payloads

### Changed

- a filler of shingles is a word like others

## [19.9.0](https://github.com/viljami/edgewit/compare/v19.8.0...v19.9.0) - 2026-12-25

### Added

- parts of compound words by their hyphens

### Other

- update Cargo.lock dependencies
- edgewit-hunspell counts towards releases

## [19.8.0](https://github.com/viljami/edgewit/compare/v19.7.0...v19.8.0) - 2026-12-25

### Added

- words and rules of analyzers from files
- stems from Hunspell dictionaries

## [19.7.0](https://github.com/viljami/edgewit/compare/v19.6.0...v19.7.0) - 2026-12-25

### Added

- the min_hash token filter

## [19.6.0](https://github.com/viljami/edgewit/compare/v19.5.0...v19.6.0) - 2026-12-25

### Added

- search.allow_expensive_queries

## [19.5.0](https://github.com/viljami/edgewit/compare/v19.4.0...v19.5.0) - 2026-12-25

### Added

- did you mean, for names spelled wrong

## [19.4.0](https://github.com/viljami/edgewit/compare/v19.3.0...v19.4.0) - 2026-12-25

### Added

- geotile_grid as a source of composite

## [19.3.0](https://github.com/viljami/edgewit/compare/v19.2.0...v19.3.0) - 2026-12-25

### Added

- _rank_eval, how well searches rank rated documents

## [19.2.0](https://github.com/viljami/edgewit/compare/v19.1.0...v19.2.0) - 2026-12-25

### Added

- queries as Lucene shows them

### Fixed

- reasons of _explain without the boost, as OpenSearch gives them

## [19.1.0](https://github.com/viljami/edgewit/compare/v19.0.0...v19.1.0) - 2026-12-25

### Added

- simulated templates, groups of searches, error_trace, wrapped queries and bodies in the URL

## [19.0.0](https://github.com/viljami/edgewit/compare/v18.0.0...v19.0.0) - 2026-12-25

### Added

- [**breaking**] numbers in a format in docvalue_fields, and no date format with a mistake

## [18.0.0](https://github.com/viljami/edgewit/compare/v17.1.0...v18.0.0) - 2026-12-25

### Added

- [**breaking**] every rewrite method, and 1M is no length of time

### Fixed

- [**breaking**] composite reads after as its sources do, and orders dates as dates

## [17.1.0](https://github.com/viljami/edgewit/compare/v17.0.1...v17.1.0) - 2026-12-25

### Added

- distance_feature, and terms with values from documents

## [17.0.1](https://github.com/viljami/edgewit/compare/v17.0.0...v17.0.1) - 2026-12-25

### Fixed

- *(aggs)* what is significant in joined histogram buckets counts every document once

## [17.0.0](https://github.com/viljami/edgewit/compare/v16.3.1...v17.0.0) - 2026-12-24

### Fixed

- [**breaking**] refuse what OpenSearch refuses

## [16.3.1](https://github.com/viljami/edgewit/compare/v16.3.0...v16.3.1) - 2026-12-24

### Other

- update Cargo.lock dependencies

## [16.3.0](https://github.com/viljami/edgewit/compare/v16.2.0...v16.3.0) - 2026-12-24

### Added

- the more_like_this query

## [16.2.0](https://github.com/viljami/edgewit/compare/v16.1.1...v16.2.0) - 2026-12-24

### Added

- the combined_fields query

## [16.1.1](https://github.com/viljami/edgewit/compare/v16.1.0...v16.1.1) - 2026-12-24

### Fixed

- SHOW patterns, multi-fields in SQL, X-Opaque-Id and empty samples

## [16.1.0](https://github.com/viljami/edgewit/compare/v16.0.0...v16.1.0) - 2026-12-24

### Added

- the span queries

## [16.0.0](https://github.com/viljami/edgewit/compare/v15.4.0...v16.0.0) - 2026-12-24

### Added

- [**breaking**] queries, aggregations and sorts see masked fields as their masks ([#642](https://github.com/viljami/edgewit/pull/642))

## [15.4.0](https://github.com/viljami/edgewit/compare/v15.3.0...v15.4.0) - 2026-12-24

### Added

- the intervals query

## [15.3.0](https://github.com/viljami/edgewit/compare/v15.2.0...v15.3.0) - 2026-12-24

### Added

- collapse in one pass, and composite pages past 65,535 buckets ([#639](https://github.com/viljami/edgewit/pull/639))

## [15.2.0](https://github.com/viljami/edgewit/compare/v15.1.0...v15.2.0) - 2026-12-24

### Added

- missing_bucket and missing_order in composite

## [15.1.0](https://github.com/viljami/edgewit/compare/v15.0.1...v15.1.0) - 2026-12-24

### Added

- point in time, _reindex and by-query requests for users with restricted roles

## [15.0.1](https://github.com/viljami/edgewit/compare/v15.0.0...v15.0.1) - 2026-12-24

### Fixed

- a list of inner_hits cannot sort by a masked field or explain
- the groups of a collapse hide what the alias or the role hides

## [15.0.0](https://github.com/viljami/edgewit/compare/v14.13.0...v15.0.0) - 2026-12-24

### Added

- expressions in the groups and aggregates of SQL and PPL ([#627](https://github.com/viljami/edgewit/pull/627))
- [**breaking**] only nested sees the fields of nested objects

## [14.13.0](https://github.com/viljami/edgewit/compare/v14.12.0...v14.13.0) - 2026-12-24

### Added

- saved queries with percolator and percolate ([#626](https://github.com/viljami/edgewit/pull/626))

## [14.12.0](https://github.com/viljami/edgewit/compare/v14.11.0...v14.12.0) - 2026-12-24

### Added

- expressions in the conditions and orders of SQL and PPL

## [14.11.0](https://github.com/viljami/edgewit/compare/v14.10.0...v14.11.0) - 2026-12-24

### Added

- fields searched by default, a limit for highlighting, and other names of endpoints ([#618](https://github.com/viljami/edgewit/pull/618))

## [14.10.0](https://github.com/viljami/edgewit/compare/v14.9.0...v14.10.0) - 2026-12-24

### Added

- 137 functions, CASE and CAST in SQL and PPL

### Fixed

- nested scores no object that nobody asks the score of
- a function_score beside a filter scores only what the filter lets through

## [14.9.0](https://github.com/viljami/edgewit/compare/v14.8.0...v14.9.0) - 2026-12-24

### Added

- parents and children with join ([#617](https://github.com/viljami/edgewit/pull/617))

## [14.8.0](https://github.com/viljami/edgewit/compare/v14.7.0...v14.8.0) - 2026-12-24

### Added

- SQL and PPL in a cluster ([#613](https://github.com/viljami/edgewit/pull/613))

## [14.7.0](https://github.com/viljami/edgewit/compare/v14.6.0...v14.7.0) - 2026-12-24

### Added

- sort by distance and by the objects of a list, terms_set, and collate ([#610](https://github.com/viljami/edgewit/pull/610))

## [14.6.0](https://github.com/viljami/edgewit/compare/v14.5.0...v14.6.0) - 2026-12-24

### Added

- rank_feature, rank_features and search_as_you_type fields ([#600](https://github.com/viljami/edgewit/pull/600))

## [14.5.0](https://github.com/viljami/edgewit/compare/v14.4.0...v14.5.0) - 2026-12-24

### Added

- _termvectors and _mtermvectors, the words of a document ([#608](https://github.com/viljami/edgewit/pull/608))

## [14.4.0](https://github.com/viljami/edgewit/compare/v14.3.0...v14.4.0) - 2026-12-24

### Added

- a keyword with index: false writes no terms

## [14.3.0](https://github.com/viljami/edgewit/compare/v14.2.0...v14.3.0) - 2026-12-24

### Added

- search pipelines, with seven of OpenSearch's processors ([#603](https://github.com/viljami/edgewit/pull/603))

## [14.2.0](https://github.com/viljami/edgewit/compare/v14.1.0...v14.2.0) - 2026-12-24

### Added

- search, sort and count by _id, _index and _seq_no

## [14.1.0](https://github.com/viljami/edgewit/compare/v14.0.0...v14.1.0) - 2026-12-24

### Added

- token_count and constant_keyword fields

## [14.0.0](https://github.com/viljami/edgewit/compare/v13.2.0...v14.0.0) - 2026-12-24

### Added

- [**breaking**] histogram and date_histogram of ranges, with hard_bounds, order and offset

## [13.2.0](https://github.com/viljami/edgewit/compare/v13.1.0...v13.2.0) - 2026-12-24

### Added

- search templates, typed_keys, and the URL parameters of _search

### Fixed

- nested bool queries score to the last digit

## [13.1.0](https://github.com/viljami/edgewit/compare/v13.0.0...v13.1.0) - 2026-12-24

### Added

- integer_range, long_range, float_range, double_range, date_range and ip_range

## [13.0.0](https://github.com/viljami/edgewit/compare/v12.2.0...v13.0.0) - 2026-12-24

### Added

- ip_range, geo_distance, geohash_grid, geotile_grid, rare_terms, adjacency_matrix, auto_date_histogram, variable_width_histogram, significant_terms, significant_text, sampler and diversified_sampler
- [**breaking**] locale on dates, and index.mapping.coerce

### Changed

- nested queries are answered from columns where each object has one value

## [12.2.0](https://github.com/viljami/edgewit/compare/v12.1.0...v12.2.0) - 2026-12-24

### Added

- the tokenizers classic and uax_url_email, and the analyzer snowball

## [12.1.0](https://github.com/viljami/edgewit/compare/v12.0.0...v12.1.0) - 2026-12-24

### Added

- dfs_query_then_fetch sums the statistics of every node
- vector search

## [12.0.0](https://github.com/viljami/edgewit/compare/v11.0.0...v12.0.0) - 2026-12-24

### Added

- [**breaking**] expand_wildcards, ignore_unavailable and allow_no_indices work as in OpenSearch
- GET _mapping/field, and mappings leave out the fields a role hides
- [**breaking**] norms, similarity, boost, index options, pairs, starts and fielddata of text fields
- fields on every field type
- null_value, copy_to, coerce and meta in mappings

### Fixed

- [**breaking**] a refused document says why, and a geohash is the corner of its cell
- a monitor's run is in the statistics before its alerts can be found
- taking voters out cannot leave the cluster unable to decide
- a small document and fielddata cannot take all memory
- words across fields with stop words, and a lone star without points on a map
- [**breaking**] a lone star, exists with a pattern, and the words and numbers in a query's text as in OpenSearch
- a point with multi-fields is copied whole

## [11.0.0](https://github.com/viljami/edgewit/compare/v10.0.0...v11.0.0) - 2026-12-24

### Added

- adaptive replica selection, weighted routing and zone decommission

### Changed

- acknowledging alerts looks each up once

### Fixed

- [**breaking**] a small request of metrics cannot take all memory
- forwarding reads on after a page that ended early
- a read of the change feed takes a bounded amount of memory
- _msearch and _mget count the answers they keep
- [**breaking**] messages and mail logins of alerting have limits
- a sort with unmapped_type and an aggregation with missing read no hidden field
- a nested query with terms no longer stops the node when no document can match
- [**breaking**] one document or a small bulk cannot take all memory or hold a core
- _delete_by_query and _update_by_query with refresh=true refresh the replicas
- a replica whose primary dies during a copy of segments keeps its last commit

### Other

- alerting, metrics and notifications count towards releases

## [10.0.0](https://github.com/viljami/edgewit/compare/v9.0.1...v10.0.0) - 2026-12-24

### Added

- alerting, and notification channels for Slack, Microsoft Teams, Amazon Chime, webhooks and email ([#548](https://github.com/viljami/edgewit/pull/548))
- single sign-on with OpenID Connect, SAML, LDAP and Active Directory ([#533](https://github.com/viljami/edgewit/pull/533))
- legacy index templates
- geo_shape fields, and the geo_shape and geo_polygon queries
- the audit log records what a node started with
- [**breaking**] nodes that only search
- Prometheus remote write
- OpenTelemetry metrics straight from devices
- every stemmer of OpenSearch, and compound words
- wildcard, flat_object, match_only_text and binary fields

### Changed

- the schedulers have a file of their own
- *(cluster)* one place decides what a refused change puts back

### Fixed

- a SAML answer cannot stop the node, and a provider that hangs holds up sign-in once
- a pipeline that splits metrics cannot take more memory than writes may
- a small request that a pipeline splits cannot take more memory than writes may
- encryption reaches files behind links, and its settings work with dots
- a snapshot cut short ends, and a restore is whole or fails ([#514](https://github.com/viljami/edgewit/pull/514))
- hits sorted on a masked field, and explain, no longer show its values
- [**breaking**] query strings drop a clause without words, and a boost below 0 is refused
- a public key that cannot be used is never taken for a secret

## [9.0.1](https://github.com/viljami/edgewit/compare/v9.0.0...v9.0.1) - 2026-12-23

### Fixed

- a join gives up on a cluster manager that is silent
- a primary that is back within 5 seconds brings its replicas up to date

## [9.0.0](https://github.com/viljami/edgewit/compare/v8.3.0...v9.0.0) - 2026-12-23

### Added

- profile tells what each part of a search took
- highlight shows where the marked words stand
- contexts of the completion suggester, and geo points as a geohash or GeoJSON
- split_document makes many documents of one while ingesting
- [**breaking**] sign in with JSON Web Tokens, configured in OpenSearch's config.yml
- field aliases
- all 83 built-in date formats and date_nanos
- half_float, scaled_float and unsigned_long
- the thai analyzer and tokenizer

### Fixed

- the dls query of a role reads aliases of the fields that it hides or masks
- the dls query of a role reads the fields that its fls hides
- a synonym rule with thousands of equal words no longer blocks writes
- the lock file has the version of the crate for test ports
- an unknown key in an add action names the action
- one search with many buckets could take a small node down
- *(cluster)* undo the first change of a cluster when Raft refuses it
- a disk budget keeps the only index of an alias, which clients write to
- unsigned sort keys come last, so older nodes read the others
- nodes that share a repository directory write the same file at once

## [8.3.0](https://github.com/viljami/edgewit/compare/v8.2.0...v8.3.0) - 2026-12-23

### Added

- _cat APIs sort with s, take short names and patterns in h, and answer help

## [8.2.0](https://github.com/viljami/edgewit/compare/v8.1.0...v8.2.0) - 2026-12-23

### Added

- a change feed that waits, reads only what changed and applies dls and fls
- failed logins count on every node of a cluster
- change encryption keys, and turn encryption off
- encrypt snapshot repositories with a shared key

### Fixed

- turning encryption off removes files a crash left half written
- deletes of another primary are not taken for those already copied

## [8.1.0](https://github.com/viljami/edgewit/compare/v8.0.0...v8.1.0) - 2026-12-23

### Added

- suggest, with the term and phrase suggesters
- aliases of data streams

## [8.0.0](https://github.com/viljami/edgewit/compare/v7.14.0...v8.0.0) - 2026-12-23

### Added

- synonyms through an API
- [**breaking**] skip values that do not fit their field, refuse metadata names
- leave out the fields that conflict with the mapping

## [7.14.0](https://github.com/viljami/edgewit/compare/v7.13.0...v7.14.0) - 2026-12-23

### Added

- a disk budget for ISM policies
- encrypt everything under data_dir with a key from a file

## [7.13.0](https://github.com/viljami/edgewit/compare/v7.12.0...v7.13.0) - 2026-12-23

### Added

- rescore, matched_queries, explain in searches and search window settings
- search a snapshot without restoring it
- pipelines may move a document in a cluster
- sort by missing values, modes and types
- keep shards in object storage and bring a lost node's back
- bucket_sort, bucket_selector, serial_diff and the pipelines beside buckets
- filter, global and missing aggregations, include and exclude in terms
- the geoip ingest processor
- percentile_ranks, weighted_avg, median_absolute_deviation, geo_bounds and geo_centroid
- the user_agent ingest processor

### Changed

- a follower's start keeps its state on the heap

### Fixed

- a cluster of 7.13 nodes moves documents in pipelines
- a pipeline moves a document only where its user may write
- a cluster of 7.13 nodes searches snapshots
- Grafana moving averages work again

## [7.12.0](https://github.com/viljami/edgewit/compare/v7.11.0...v7.12.0) - 2026-12-23

### Added

- normalizers and split_queries_on_whitespace on keyword fields

## [7.11.0](https://github.com/viljami/edgewit/compare/v7.10.0...v7.11.0) - 2026-12-23

### Added

- the ISM actions read_only, read_write, force_merge, replica_count, index_priority, close and open

### Fixed

- ISM actions need 7.11
- _forcemerge to one segment writes a segment with deleted documents again

## [7.10.0](https://github.com/viljami/edgewit/compare/v7.9.1...v7.10.0) - 2026-12-23

### Added

- synonyms, n-grams, shingles and the other filters that add words

### Fixed

- index policies take snapshots before the metadata lock
- the length of a fingerprint counts its separators

## [7.9.1](https://github.com/viljami/edgewit/compare/v7.9.0...v7.9.1) - 2026-12-23

### Fixed

- ask a remote cluster before taking the metadata lock

## [7.9.0](https://github.com/viljami/edgewit/compare/v7.8.0...v7.9.0) - 2026-12-23

### Added

- _clone, _split and _shrink
- index blocks and PUT /{index}/_block/{block}
- alias routing, and queries on _routing
- index.routing_partition_size, and number_of_routing_shards in effect
- balance each index over the nodes, and total_shards_per_node
- match_none, dis_max, boosting and function_score queries

### Changed

- a test module for the blocks of a catalog
- the shards a search reads, in a module of their own

### Fixed

- a restore turns the blocks of an index on after its documents are in
- placement settings wait for nodes from 7.7 on

### Other

- weigh each index from 7.9 on, the release this ships in
- name the tests of the load
- name the tests of the node limit

## [7.8.0](https://github.com/viljami/edgewit/compare/v7.7.0...v7.8.0) - 2026-12-23

### Added

- _cat/segment_replication

## [7.7.0](https://github.com/viljami/edgewit/compare/v7.6.0...v7.7.0) - 2026-12-23

### Added

- custom analyzers
- a write waits for an active primary up to its timeout
- _cluster/stats, level=shards, _cat/nodeattrs and _cat/fielddata

### Fixed

- _recovery shows a copy done as soon as health counts it
- a pattern tokenizer whose tokens overlap stops at the budget

## [7.6.0](https://github.com/viljami/edgewit/compare/v7.5.0...v7.6.0) - 2026-12-23

### Added

- post_filter, min_score, terminate_after and indices_boost in a search
- routing in by query requests, dest.routing and pipelines

### Fixed

- a request on many indices after a restart opens several at once
- a node cut off from its cluster answers searches and forwarded requests soon
- a rollup job in a cluster no longer hangs and holds up other changes
- query_string keeps capitals where the analyzer does, reads take cluster_manager_timeout
- a batch forwarded twice does not stop its rule
- deleting a snapshot that is still being written answers 200

## [7.5.0](https://github.com/viljami/edgewit/compare/v7.4.0...v7.5.0) - 2026-12-23

### Added

- the limit on waiting searches covers what nodes ask each other for

### Fixed

- searches do not wait for the disk syncs of writes

## [7.4.0](https://github.com/viljami/edgewit/compare/v7.3.0...v7.4.0) - 2026-12-23

### Added

- cross_fields in multi_match and query_string
- phrase_prefix and bool_prefix in multi_match and query_string

### Fixed

- a change the cluster did not accept leaves no new metadata file
- replication and forwarding copy a document with line breaks as one document
- a keyword without an index and doc values writes no terms

## [7.3.0](https://github.com/viljami/edgewit/compare/v7.2.3...v7.3.0) - 2026-12-23

### Added

- time_zone in range and query_string

## [7.2.3](https://github.com/viljami/edgewit/compare/v7.2.2...v7.2.3) - 2026-12-23

### Fixed

- a _bulk refused in a cluster writes nothing on any node

## [7.2.2](https://github.com/viljami/edgewit/compare/v7.2.1...v7.2.2) - 2026-12-23

### Fixed

- a change that meets an election waits for the next manager

## [7.2.1](https://github.com/viljami/edgewit/compare/v7.2.0...v7.2.1) - 2026-12-23

### Fixed

- a refresh that fails on another node is no longer answered as a success

## [7.2.0](https://github.com/viljami/edgewit/compare/v7.1.0...v7.2.0) - 2026-12-23

### Added

- a search asks the next copy of a shard

## [7.1.0](https://github.com/viljami/edgewit/compare/v7.0.0...v7.1.0) - 2026-12-23

### Added

- scroll and point in time follow routing and preference
- analyzers for Brazilian, CJK, Galician and Greek

## [7.0.0](https://github.com/viljami/edgewit/compare/v6.2.0...v7.0.0) - 2026-12-22

### Fixed

- [**breaking**] simple_query_string reads its operators as OpenSearch does
- [**breaking**] match_phrase_prefix needs a text field, and case_insensitive a field with letters
- highlight marks a phrase's words inside the phrase, and term takes case_insensitive

## [6.2.0](https://github.com/viljami/edgewit/compare/v6.1.0...v6.2.0) - 2026-12-22

### Added

- reindex from a remote cluster
- a replica that holds more than its new primary is taken back

### Fixed

- an index that lost a primary can be rolled over
- a nested group of a bool is compiled once

## [6.1.0](https://github.com/viljami/edgewit/compare/v6.0.1...v6.1.0) - 2026-12-22

### Added

- data streams roll over
- data streams
- an older release refuses to start on newer data
- forwarding rules copy an index to a central OpenSearch

### Changed

- name ADR 0131 for writes between nodes

### Fixed

- an alias of a closed index refuses reads
- a node does not start on a damaged write-ahead log

## [6.0.1](https://github.com/viljami/edgewit/compare/v6.0.0...v6.0.1) - 2026-12-22

### Fixed

- highlight marks a keyword value whole

## [6.0.0](https://github.com/viljami/edgewit/compare/v5.2.1...v6.0.0) - 2026-12-22

### Added

- [**breaking**] cluster settings that protect a cluster work as in OpenSearch

## [5.2.1](https://github.com/viljami/edgewit/compare/v5.2.0...v5.2.1) - 2026-12-22

### Fixed

- _cat/indices no longer makes the files of indices never written to
- a damaged snapshot chunk fails the restore, and a login during a security change is not cached
- a segment replica writes its pending records to a new log segment before it deletes the old ones

## [5.2.0](https://github.com/viljami/edgewit/compare/v5.1.0...v5.2.0) - 2026-12-22

### Added

- a replica keeps what it has after a failover

### Fixed

- refuse sidecar forwarding when the caller's identity cannot be conveyed ([#369](https://github.com/viljami/edgewit/pull/369))
- words in query_string, scroll totals, and slow terms on many values

## [5.1.0](https://github.com/viljami/edgewit/compare/v5.0.0...v5.1.0) - 2026-12-22

### Added

- a node refuses writes other nodes send past its memory limit

### Fixed

- a full disk no longer loses acknowledged documents
- only a full node's 429 is sent again
- a replaced copy's merges end before its files are removed
- a replaced copy's index writer ends before its files are removed
- a refresh no longer fails while a replica is copied again

## [5.0.0](https://github.com/viljami/edgewit/compare/v4.1.0...v5.0.0) - 2026-12-22

### Added

- the nested and reverse_nested aggregations
- nested queries show their inner_hits
- [**breaking**] nested queries match within one object

### Changed

- terms in terms, composite and multi_terms are 3 to 9 times faster

### Fixed

- EDGEWIT_SECURITY__DASHBOARDS__* variables are read
- requests give up on a node once the cluster counts it as gone

## [4.1.0](https://github.com/viljami/edgewit/compare/v4.0.0...v4.1.0) - 2026-12-22

### Added

- searches past thread_pool.search.queue_size get a 429
- analyzers for Arabic, Bengali, Bulgarian, Czech, Hindi, Indonesian, Latvian, Persian and Sorani

### Fixed

- a write is tried again after the manager's 429 too
- a write whose new field cannot be mapped for want of a manager answers 503

## [4.0.0](https://github.com/viljami/edgewit/compare/v3.58.0...v4.0.0) - 2026-12-22

### Added

- [**breaking**] the first write to a missing index creates it
- analyzers for French, German, Italian, Portuguese, Spanish and Swedish

### Fixed

- half a shard copy no longer counts as a whole one
- a bulk waits until this node has applied the state that places a new index
- a first write waits until this node has the shards of the new index

## [3.58.0](https://github.com/viljami/edgewit/compare/v3.57.0...v3.58.0) - 2026-12-22

### Added

- document writes past indexing_pressure.memory.limit get a 429
- analyzers for Armenian, Basque, Catalan, Estonian and Lithuanian

## [3.57.0](https://github.com/viljami/edgewit/compare/v3.56.0...v3.57.0) - 2026-12-22

### Added

- analyzers for eight more languages

## [3.56.0](https://github.com/viljami/edgewit/compare/v3.55.0...v3.56.0) - 2026-12-22

### Added

- hidden indices, index.hidden and expand_wildcards

### Changed

- the maintenance routes have their own file

### Fixed

- moving a single node into a cluster covers its hidden indices

## [3.55.0](https://github.com/viljami/edgewit/compare/v3.54.0...v3.55.0) - 2026-12-22

### Added

- fuzziness on match and multi_match, and the match_bool_prefix query

### Fixed

- _validate/query no longer shows the filter of the user's role

## [3.54.0](https://github.com/viljami/edgewit/compare/v3.53.0...v3.54.0) - 2026-12-22

### Added

- the clause limit holds for the whole query, and limits fail with OpenSearch's errors
- the english and finnish analyzers

## [3.53.0](https://github.com/viljami/edgewit/compare/v3.52.1...v3.53.0) - 2026-12-22

### Added

- searches stop at their timeout and when their client leaves

## [3.52.1](https://github.com/viljami/edgewit/compare/v3.52.0...v3.52.1) - 2026-12-22

### Fixed

- ignore_above, index: false and doc_values: false work as in OpenSearch

## [3.52.0](https://github.com/viljami/edgewit/compare/v3.51.1...v3.52.0) - 2026-12-22

### Added

- requests wait for a cluster manager, up to cluster_manager_timeout
- OpenSearch's limits on fields, depth and nested objects

## [3.51.1](https://github.com/viljami/edgewit/compare/v3.51.0...v3.51.1) - 2026-12-22

### Changed

- search counts, shard choice, range buckets and time values have their own files

## [3.51.0](https://github.com/viljami/edgewit/compare/v3.50.0...v3.51.0) - 2026-12-22

### Added

- regular expressions are limited to index.max_regex_length

## [3.50.0](https://github.com/viljami/edgewit/compare/v3.49.0...v3.50.0) - 2026-12-22

### Added

- writes take if_seq_no and if_primary_term, and updates retry_on_conflict

### Changed

- the bulk parser has its own file

## [3.49.0](https://github.com/viljami/edgewit/compare/v3.48.0...v3.49.0) - 2026-12-22

### Added

- accept the storage settings that clients and log shippers send

## [3.48.0](https://github.com/viljami/edgewit/compare/v3.47.0...v3.48.0) - 2026-12-22

### Added

- searches count their memory and fail before the node runs out

## [3.47.0](https://github.com/viljami/edgewit/compare/v3.46.0...v3.47.0) - 2026-12-22

### Added

- cross-cluster _count and _msearch
- OpenSearch's limits on the clauses and terms of a query

### Fixed

- a failover no longer loses acknowledged writes on a replica
- a refresh in the middle of a search no longer returns the wrong documents
- bulk writes during a primary move no longer answer 500

## [3.46.0](https://github.com/viljami/edgewit/compare/v3.45.0...v3.46.0) - 2026-12-22

### Added

- segment replication

### Fixed

- query_string is lenient over every field and scores the best field

## [3.45.0](https://github.com/viljami/edgewit/compare/v3.44.0...v3.45.0) - 2026-12-22

### Added

- security changes and API keys in a cluster ([#280](https://github.com/viljami/edgewit/pull/280))
- background tasks across a cluster ([#279](https://github.com/viljami/edgewit/pull/279))
- custom routing ([#278](https://github.com/viljami/edgewit/pull/278))
- slice for scroll and point in time ([#277](https://github.com/viljami/edgewit/pull/277))
- point in time in a cluster ([#276](https://github.com/viljami/edgewit/pull/276))
- scroll in a cluster ([#275](https://github.com/viljami/edgewit/pull/275))
- top_hits and filters aggregations across nodes in a cluster ([#274](https://github.com/viljami/edgewit/pull/274))
- collapse across nodes in a cluster ([#273](https://github.com/viljami/edgewit/pull/273))
- Dashboards saved objects kept per tenant ([#272](https://github.com/viljami/edgewit/pull/272))
- _validate/query and _explain in a cluster ([#270](https://github.com/viljami/edgewit/pull/270))
- Dashboards tenants and their permissions ([#271](https://github.com/viljami/edgewit/pull/271))
- document- and field-level security in a cluster ([#269](https://github.com/viljami/edgewit/pull/269))
- cross-cluster replication follower_stats and leader_stats ([#268](https://github.com/viljami/edgewit/pull/268))
- API keys (apitokens) as OpenSearch 3.7's security plugin has them ([#267](https://github.com/viljami/edgewit/pull/267))
- cross-cluster replication auto-follow rules ([#266](https://github.com/viljami/edgewit/pull/266))
- field masking (masked_fields) in roles ([#265](https://github.com/viljami/edgewit/pull/265))
- change feed and replication leaders across a cluster ([#264](https://github.com/viljami/edgewit/pull/264))
- audit log to another cluster or a webhook ([#263](https://github.com/viljami/edgewit/pull/263))
- cross-cluster replication of follower indices ([#262](https://github.com/viljami/edgewit/pull/262))
- cross-cluster search with alias:index ([#261](https://github.com/viljami/edgewit/pull/261))

### Other

- Remote clusters and GET /_remote/info (C12) ([#259](https://github.com/viljami/edgewit/pull/259))
- Audit security configuration and settings changes ([#258](https://github.com/viljami/edgewit/pull/258))

## [3.44.0] and earlier

Until 3.44.0 CI bumped the version on every merge to `main`, so each of those releases is one merged pull request:
see the [commit history](https://github.com/viljami/edgewit/commits/v3.44.0).

[3.44.0]: https://github.com/viljami/edgewit/tree/v3.44.0
