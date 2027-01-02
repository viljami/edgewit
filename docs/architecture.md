# Edgewit architecture

Owned by the lead dev. Describes how the code is laid out and why; decisions are recorded in `docs/adr/`.
What we build is in `docs/spec.md`.

## Crates

| Crate | Role |
|---|---|
| `edgewit-core` | Library: indices, durable writes, search, aggregations. No HTTP. |
| `edgewit` | Library + binary. The library exposes `app()`, the axum router, and `serve()`, the hyper-util accept loop; the binary loads config, starts logging and calls `serve(listener, app())`. |
| `edgewit-cluster` | The cluster's replicated state (ADR 0022): `ClusterState` and its commands, allocation, the Raft log store, state machine and network (openraft), and the transport's HTTP client. No API handlers. |
| `edgewit-objectstore` | Snapshot repositories in object stores (ADR 0068 to 0071): `s3`, `azure` and `gcs` with signed requests, behind `edgewit-core`'s `snapshot::store`. |
| `edgewit-metrics` | Metrics as clients send them, and the document of each data point (ADRs 0175, 0190): `wire` reads protobuf where it is, `otlp` OpenTelemetry's requests in protobuf and JSON, `remote_write` Prometheus's, `document` has the fields. No HTTP. |
| `edgewit-crypto` | The one rustls crypto provider (ring, ADR 0025): assembled from parts rustls does not deprecate and passed to every `builder_with_provider`. |
| `edgewit-ml` | Connectors and models as OpenSearch's ML Commons plugin has them (ADR 0340): their configuration, the requests a model server gets, and what its answers mean. No HTTP. |
| `edgewit-bitmap` | Roaring bitmaps (ADR 0501): reads the portable format of 32-bit and 64-bit numbers, and tells which numbers are in it. No dependencies |
| `edgewit-expression` | Lucene's expressions, OpenSearch's script language for numbers (ADR 0499): `lexer` and `parser` read a formula, `compile` finds its functions and names, `run` reckons it with the numbers that the caller has for the names |
| `edgewit-painless` | Painless, OpenSearch's script language (ADR 0486): `lexer` and `parser` read a script, `check` gives every part its type and looks up methods in `classes`, `run` walks over the result with limits for time, memory, loops and depth. `value` and `map` are Java's values, `pattern` its regular expressions. It knows nothing of indices |
| `edgewit-learn` | Algorithms that learn from rows of numbers, as ML Commons trains them (ADR 0484): tables, requests, k-means, the two regressions, forests, summaries, the groups behind a change, and what they learned. No HTTP. |
| `edgewit-encoder` | Runs small models (BERT and its relatives) on the processor (ADR 0342, ADR 0343): reads archives with ONNX or TorchScript weights, cuts texts, computes vectors, scores for pairs of texts, and the words that stand for a text (ADR 0344). |
| `edgewit-wordpiece` | Cuts words into the pieces of a vocabulary as BERT does, and has BERT's vocabulary with the weight of each piece (ADR 0344). For the analyzers of `edgewit-core` and the tokenizers of `edgewit-encoder`. |
| `edgewit-find` | Searches over a list of documents in memory, for the plugins' `_search` (ADR 0340). |
| `edgewit-flow` | Workflows that set things up (ADR 0430): templates, their order, and what each step asks for, without IO. |
| `edgewit-sidecar` | **Example, not a workspace member** (ADR 0030): binary `edgewit-sidecar` streams NATS JetStream (`nats`) or Apache Iggy (`iggy`) into `_bulk`, acknowledging each message after Edgewit did. Not built by CI, not in the image. |
| `edgewit-security` | Users, roles, role mappings and action groups as OpenSearch's security plugin has them (ADR 0032): the YAML files, privileges, passwords, which permission each endpoint needs, and the security REST API's resources. No HTTP. |
| `edgewit-e2e` | Tests only, against a running container (`EDGEWIT_URL`) or real OpenSearch (oracle). |
| `edgewit-bench` | The memory and comparison benchmarks (`docs/benchmarks.md`). Never shipped. |
| `edgewit-testkit-snapshot` | Test-only helper for the compat tests' snapshots. Never shipped. |
| `edgewit-testkit-mmdb` | Test-only writer of small MaxMind databases (ADR 0154). Never shipped. |
| `edgewit-testkit-kerberos` | Test-only: the keytab of a service, and the Kerberos tokens of its users (ADR 0313). Never shipped. |
| `edgewit-testkit-ports` | Test-only: ports for the servers tests start, below those the kernel gives to connections. Never shipped. |

## `crates/edgewit` foundation modules (M1)

One module per file, 500 lines or fewer; unit tests in `src/<module>/tests.rs`.

| Module | Responsibility | Introduced by |
|---|---|---|
| `lib.rs` | `pub fn app() -> axum::Router`: every route plus the fallbacks | T-002 |
| `main.rs` | Startup: `--version`, config, logging, bind, `serve` | T-002, then T-005/T-006 |
| `serve` | Accept loop: hyper-util auto builder (HTTP/1.1 + h2c) with `TokioTimer`, so hyper's header-read timeout runs; `serve_tls` adds a rustls handshake first | T-002, ADR 0021 |
| `tls` | The rustls acceptor from `tls.cert_file` and `tls.key_file` (ALPN `h2`, `http/1.1`), and the check of client certificates; `tls::renew` holds the certificates of the API and the transport and reads them again, `tls::session` what a handshake agreed on | ADR 0021, ADR 0312, ADR 0399 |
| `info` | `GET`/`HEAD /`; `OPENSEARCH_VERSION` and build metadata | T-002 |
| `render` | JSON responses, `?pretty` | T-002 |
| `error` | `OpenSearchError` (spec §5 error shape), unknown-route and 405 fallbacks | T-003 |
| `params` | Per-route query parameter allow lists, `unrecognized parameter` errors | T-004 |
| `health` | `GET /_cluster/health` | T-004 |
| `config` (+ `config/env`) | `Config`, `load(args, env)`: file, env, defaults, fail-fast validation | T-005 |
| `logging` | tracing subscriber from `log.level` | T-006 |
| `openapi` | utoipa document, `/_edgewit/openapi.json`, `/_edgewit/docs` | T-007 |

## Index lifecycle (M2, ADR 0005)

`edgewit-core` modules (one per file, unit tests in sibling `tests.rs`):

| Module | Responsibility | Introduced by |
|---|---|---|
| `catalog` | `Catalog`: open `data_dir`, durable create/delete/mapping update via atomic `catalog.json` replace, `resolve` | T-40 split |
| `error` | `IndexError { kind, reason, index, … }`: OpenSearch's error type plus the fields its body carries | T-40 split, T-89 |
| `create_body` | `PUT /{index}` body: top-level keys, `aliases`; delegates to `settings` and `mapping` | T-53 |
| `settings` | The create body's `settings` | T-40 split |
| `render` | An index as `GET /{index}` shows it | T-50 |
| `mapping` (+ `mapping/merge`, `mapping/dynamic`) | `Mappings` model, parsing, rendering; `merge` adds fields for `PUT _mapping`; `dynamic` infers the fields a document adds under `dynamic: true` (ADR 0026) | T-53–T-56, T-60, T-171 |
| `name` | Index name rules | T-40 split |

`crates/edgewit` adds `indices` (`/{index}`), `mappings` (`/{index}/_mapping` and `/_mapping/field`) and `cat` (`/_cat/indices`). `health`
counts one active primary per shard and one unassigned copy per replica (ADR 0019).

## Documents (M3, ADR 0006)

`edgewit-core` modules:

| Module | Responsibility |
|---|---|
| `engine` | `Engine`: the catalog plus one `Shard` per index shard, shard 0 in `<data_dir>/indices/<uuid>/` and shard `n` in `<uuid>/shards/<n>/` (ADR 0019); recovery gate, refresh scheduler tick, commit on shutdown |
| `routing` | The shard OpenSearch routes an `_id` to (murmur3 of the UTF-16 id, `routing_num_shards`) |
| `shard` | One shard's documents: writes serialized under one lock, which searches never take (`reading`, `store::View`), `_version`/`_seq_no`, live map for real-time GET, tombstones, refresh = commit; writes with a generated id skip the lookup and the delete (`Write`, ADR 0083) |
| `store` | The tantivy index: fixed schema (`_id`, `_source`, `_version`, `_seq_no`), commit payload with the next `_seq_no`; new indices store documents with zstd in 16 KiB blocks (ADR 0082) |
| `wal` | Write-ahead log segments: CRC-framed JSON records, fsync per append, torn-tail truncation, truncate after commit |
| `vault` | Encryption of `data_dir` (ADR 0160): `of(path)` says what a file is encrypted with; `format` is the file format, `keyring` the keys, `cache` decrypted index parts, `convert` the first encryption of existing files. `atomic_file`, `wal::sealed` and `store::sealed` use it, and `snapshot::store::sealed` for repositories (ADR 0167); anything else that keeps a file goes through `atomic_file::{read, write}` |
| `document` | A document body and its fields against the mapping, with OpenSearch's errors |
| `date_format` | Whether a value is a date in a field's built-in `format` |
| `update` | `_update` body parsing and the change it makes (merge, upsert, noop) |
| `id` | Id length check, compact document ids from time, process and counter, and random uuids (ADR 0082) |

`crates/edgewit` adds `documents` (`_doc`, `_create`), `update` (`_update`) and `refresh` (`_refresh`). The router state
is `AppState { engine }`; index handlers extract `Arc<Catalog>` from it, document handlers `Arc<Engine>`.

## Bulk (M4, ADR 0007)

`edgewit-core::bulk` parses NDJSON line by line (`Parser`, OpenSearch's request-level errors) and runs a batch of
operations (`execute`), one `Shard::write_batch` per index: one WAL append and fsync per index and batch.
`crates/edgewit` adds `bulk`, which reads the body frame by frame, writes each batch of 1000 operations or 4 MiB
before reading on (backpressure), and renders `took`, `errors` and `items`. `crates/edgewit-bench` is the memory
benchmark (spec §8a, `docs/benchmarks.md`); it is never shipped.

## Search (M5, ADR 0008)

Every document's mapped values are indexed in one tantivy JSON field, `_fields`, by dotted path (`fields`); an index
from before M5 is rebuilt from `_source` when it opens (`store`). A `keyword` with `index: false` goes to the columns of
`_norms` instead, which has no terms (`store::columns`, ADR 0231); `search::column` finds it there. `edgewit-core::search` parses the body
(`request`, `query`, `source`, with positions from `json_tree`), compiles a query per shard (`compile`, with fast
column scans in `column`), collects and orders hits (`collect`, `sort`) and counts (`count`). `date_math` resolves
`now-7d/d` style dates. `crates/edgewit` adds `search` (`_search`, `_count`).

## Aggregations (M6, ADR 0009)

`edgewit-core::aggs` parses `aggs` (`request`, `body`), resolves it per shard (`plan`), reads typed `_fields` values
(`values`), collects per shard (`state`, with `tdigest`, `distinct` for `cardinality` (ADR 0020) and `calendar`), reduces the shards (`Reduction`) and renders
the response (`render`). `search::search` runs its `Matching` collector next to the hits collector.
`histogram` parses both histograms, `histogram::keys` gives the buckets that a value or a range is in, `histogram::limits` resolves
`extended_bounds` and `hard_bounds`, and `order` parses the `order` of every aggregation that has one (ADR 0225).
`value_type` says what values are read as when a request names a type (ADR 0292).
`date_render` writes dates in a field's format. For Grafana (M11, ADR 0027): `extended` renders `extended_stats`;
`pipeline` runs the pipeline aggregations over the finished answer (ADR 0148): `arrange` orders and checks them, `path`
reads a `buckets_path`, `parent` changes the buckets it stands in and `sibling` sums up those beside it, with `moving`
(OpenSearch's `MovingFunctions`), `script` (a subset of Painless) and `decimal` (Java's `DecimalFormat`).

`filter` runs the queries of `filter` and `filters` beside the search's own, block by block, and collects `missing` and
`global` (ADR 0149); `include` decides which `terms` get a bucket, `empty_terms` adds those without documents, and
`plan::order` checks the paths buckets are ordered by.

`ip_range`, `geo_distance`, `grid` (`geohash_grid` and `geotile_grid`), `rare_terms` and `adjacency` parse those buckets
(ADR 0215). `plan::place` turns a point into its distance or cell, `reader::known` reads a segment's addresses and points
once, and `top_hits::condition` writes the query of a bucket's documents. For the objects of a `nested` bucket, `top_hits::scope` keeps their query beside it and `top_hits::objects` puts the inner hits of the documents in one order; `top_hits::picked` lists the documents of a sample (ADR 0357).

`auto_dates` widens the buckets of an `auto_date_histogram` while it collects, `varied` clusters the numbers of a
`variable_width_histogram`, and the `reduce` of each brings the shards' buckets together (ADR 0216).

`tally` counts the values of a whole segment by their numbers, and `marks` keeps a bit for each document of a block that a
range or a filter takes, so that buckets which overlap read a value once (ADR 0218). `search::column::texts` turns a range
of texts into one of numbers.

`finish` runs once a shard's search is over (ADR 0217): `significant::background` counts how many documents have each
value of a `significant_terms` or `significant_text`, `significant::heuristic` scores them, and `sample` runs the
aggregations inside a `sampler` or `diversified_sampler` on its best documents. `significant::text` reads the words.

`digests` answers `percentiles`, `percentile_ranks` and `median_absolute_deviation` from a `tdigest` or, with
`hdr`, from the histogram in `hdr` (ADR 0356), `points` holds
`geo_bounds` and `geo_centroid`, `weighted` holds `weighted_avg`, `matrix` holds `matrix_stats`, whose sums are in `matrix::moments`, and `measure` gives the one number of a metric that
orders buckets. `decimal` writes and reads numbers in a `format` (ADR 0156).

## Grafana's requests (M11, ADR 0027)

`edgewit-core::field_caps` answers `_field_caps` from the mappings (`crates/edgewit` `field_caps`), and `search::can_match`
says which indices its `index_filter` leaves out;
`crates/edgewit` `settings::get_named` serves `GET /{index}/_settings/{name}` and `flat_settings`;
`search::nested` finds the documents that may match a `nested` query (`candidates`), reads their objects into an index in
memory (`objects`, `store::memory`), runs the inner query there and joins its scores (`joined`); `inner_hits` does it
again for the hits shown (ADR 0117). `aligned` answers from the columns
instead, `search::column::objects` tells which values are whose (ADR 0278), or, for older documents, `aligned::proven` remembers where that is, and `aligned::worth` adds up the scores (ADR 0219). `aligned::plain` puts what `query_string`, `multi_match` and `match` stand for in their place, and `aligned::words` finds the keywords of a pattern (ADR 0279). The functions of `function_score` read the values of documents or of objects (`function_score::leaf::Values`, ADR 0280). A `nested` query inside another is a plan inside a plan (`aligned::inside`), whose objects `Objects::between` leads to; sorts take the same steps in `aligned::down`, and aggregations in `aggs::objects::kept` (ADR 0281). For text, `store::text::objects` keeps how many positions each object takes, and
`bm25::by_object` scores each object by the words within them (ADR 0274), and `bm25::object_counts` counts the objects that have
a word (ADR 0276). `aggs::nested` parses and checks the `nested` and `reverse_nested` aggregations, and
`aggs::objects` runs them: `kept` over the columns of a segment's objects, which `store::objects` tells apart and `search::column::objects` opens (ADR 0277), with `search::nested::aligned::objects::Asked` for the queries inside (ADR 0282), and otherwise over the objects of each block of documents. `mapping::nesting` tells whether documents, or the objects of a field,
have a field, and `search::outside` leaves out of a query what they do not have (ADR 0241).

`mapping::join` reads a `join` field and names its hidden fields, and `document::joined` checks the relation of a document (ADR 0232).
`search::related` finds children by their parents and parents by their children: `ids` numbers the ids it meets over the segments, or all of the
shard when many documents match (`ids::ordinals`, ADR 0275), and `tally` counts and scores the matches of each. `aggs::joined` keeps the documents of a bucket while a search runs, and leads to their
relatives once it has.

`search::intervals` finds words by where they are (ADR 0245): `parse` reads the rules, `build` turns them into `source`s with the analyzers and the
words of a shard, `places` walks the places of a source in a document, and `query` scores them.

`search::span_query` does so for the `span_*` queries (ADR 0246): `parse` reads the rules, `words` finds the words that a pattern stands for, and `compile` turns the
rules into a `spans::part::Part`. `spans::found` says where such a part is in a document, for `bm25::spans`, which scores it, and for `highlight::spans`, which marks it.
Phrases with synonyms of several words (`search::spans`) are parts too.

`kept_order` gives each document of an index with `index.sort` a key, which `store` keeps in the column `_order` and tantivy sorts segments by (ADR 0273).
`search::combined_fields` turns a query into a word for each clause (ADR 0248), and `bm25::combined` scores such a word in several fields as if they were one.

`search::more_like_this` turns a query into the words that tell what it likes from other documents (ADR 0249): `items` counts the words of documents, and `choose` picks the best on each
shard. The server reads the documents before (`indexed_shapes::liked`).

`search::terms_lookup` reads where the values of a `terms` are (ADR 0251), and `indexed_shapes::looked_up` finds them in the hits of a query. `search::distance_feature` scores by the distance
from a date or a place.

`search::rewrite` scores the terms that a pattern or a fuzzy term finds, as its `rewrite` says (ADR 0252), and `search::refused` is a query that fails on a shard because its method is none.

`search::percolate` runs saved queries on the documents of a request (ADR 0240; on fields that the index lacks, ADR 0291): `check` refuses a query that would not run when it is
saved, `words` says which words it needs, `documents` puts the documents into an index in memory (`store::memory`), `saved` reads
the queries worth a try, and `shown` adds slots and highlights to the hits. `shape_query::indexed` finds the documents that a request
names, and the server's `indexed_shapes` reads them.

`vector` holds what a vector is (ADR 0187): `space` the distances and their scores, `packed` its form in a column, `sketch` a
short one with a bit for each number, `read` the
values a document may give. `store::vectors` puts them in the columns of `_norms`, `mapping::knn` has the field's parameters,
and `settings::knn` the index's. `search::knn` compiles the `knn` query: `scan` compares the vectors and keeps the nearest,
which `search::gathered` hands on as a query of its own; `objects` does it for the vectors of `nested` objects.
`search::script_score` scores the documents of any query with the same scan.

`mustache` renders templates (ADR 0220): `reader` and `parse` read one as mustache.java does, `lookup` finds what a name
means, and `render` writes. `search_template` makes a search of a request, and `scripts` keeps the stored ones. In `crates/edgewit`,
`search_templates::endpoints` answers with the rendered search and `search_templates::layer`, outside users and roles, sends it on
as a `_search` or `_msearch`. `rank_eval` does the same for `_rank_eval` (ADR 0262), whose requests and metrics are in
`edgewit_core::rank_eval`; `sent_on` has what the two share.

`search_pipeline` has the processors of search pipelines (ADR 0228), `request` and `response`, and `store` keeps the pipelines. In
`crates/edgewit`, `search::piped` runs one around a search, on the body as JSON and on the rendered answer. `Pipeline::model_for` says
which model `neural_query_enricher` gives a `neural` query.

`term_vectors` lists the words of a document (ADR 0227): `request` reads what is asked, `values` finds the values of a field, `split`
analyzes them, and `best` keeps the words that `filter` wants. In `crates/edgewit`, `term_vectors::layer` sends each of several
documents to its node.

`search::{match_none, dis_max, boosting, function_score}` are the compound queries besides `bool` (ADR 0146).
`function_score::parse` reads the request, `field_value`, `random` and `decay` each hold one kind of function, `leaf` opens
them on a segment, and `scorer` joins their values with the query's score.

`search::fetch_fields` adds a hit's `fields` and `docvalue_fields` from its `_source`.

## OpenSearch Dashboards' requests (M12 to M14, ADR 0028)

`edgewit-core::mapping::options` keeps the field parameters that change nothing visible;
`mapping::dynamic` and `document` follow `dynamic` and `enabled` per object. `search::highlight` marks the
matched words of each hit's `_source` (`highlight::terms` finds what the query looks for in each field,
`highlight::phrase` the words that stand together as a phrase, `highlight::marker` puts a field together; `highlight::passages` cuts it into fragments at the sentences and words of `highlight::breaks`, `highlight::plain` as `type: plain` does); `search::{simple_query_string, phrase_prefix,
constant_score}` parse the queries Dashboards sends; `aggs::zone` gives `date_histogram` its `time_zone`
and `aggs::meta` shows each aggregation's `meta`. `crates/edgewit` adds `filter_path` (a layer over every route),
`resolve` (`_resolve/index`), `cat::{templates, plugins}`, `GET /_mapping`, `GET /_aliases`, `spellings` (a layer outside of all others
that gives `_mappings` and `/_settings` their first names, ADR 0237), and
the `_search` URL options in `search::options`.

## Index definitions (M7, ADR 0010)

The M7 token (`crates/edgewit::auth`) was removed in 3.0 (ADR 0038); `crates/edgewit::security` and
`edgewit-security` check internal users instead (M19, ADR 0032), and `security::warnings` holds the startup warnings
about exposure and cleartext passwords. `edgewit-core::definitions` reads `index_definitions_dir` and applies it to the catalog before the bind;
`Catalog::protect` makes those indices undeletable through the API.

## Full-text search (M8, ADR 0011)

`edgewit-core::analysis` tokenizes text as Lucene's analyzers do. `analysis::registry` builds an index's own analyzers from
`analysis::definitions` (`index.analysis`, ADR 0140): each is a `chain` of char filters (`offsets` keeps the places in the
original text), a `tokenizer` and `filter`s. `tokenizer::scanner` runs the tables of Lucene's `standard`, `classic` and `uax_url_email` tokenizers
(ADR 0214). `analysis::normalizer` changes the values of `keyword` fields and the queries on them (`search::normalized`, ADR 0155). `mapping::malformed` decides which fields skip a value that does not fit them, and `store::ignored` reads the names back as `_ignored` (ADR 0162); `fields::Conflicts` finds the fields that `ignore_conflicts` leaves out (ADR 0163). `java_regex` translates Java's regular expressions. `mapping::text` holds a `text` field's analyzers
and multi-fields. `store::text` writes analyzed tokens with positions to the `_text` JSON field and lengths to
`_norms`, through a tokenizer that reads the tokens back. `search::full_text` parses `match` and `match_phrase`, `search::multi_match`
parses and compiles `multi_match` (with `dis_max`, and `cross_fields` for that type), `search::term_pattern` does `prefix` and `wildcard`;
`search::text` compiles them per shard into a `bm25::TextQuery`, which scores as Lucene's BM25 (`sloppy` for
phrases with `slop`); `search::boolean` combines clauses
with Lucene's sums and rewrites; `search::stacked` finds the ways through tokens that share a position (synonyms, ADR 0147), and `search::spans` a phrase over them; `search::hit_count` applies Lucene's `exists` count shortcut.
`search::query_string` (ADR 0026) parses Lucene's classic syntax (`query_string::syntax`, tree in
`query_string::ast`), and `simple_query_string::syntax` the simple one into the same tree, and expands it per shard into those same queries; `crates/edgewit` `search::url_query` turns
the `q` URL parameter into a `query_string` body before `_search` or `_count` reads it.

## Data retention (ADR 0012)

`edgewit-core::settings` reads `index.data.retention` and `index.timestamp_field`; `Engine::expire` sweeps every index
with retention (`Shard::expire` → `Store::expire`: count, one `delete_query`, commit, so fully expired segments are
dropped). `edgewit`'s `main` runs it every `retention.check_interval_secs`. `crates/edgewit::settings` serves
`GET`/`PUT /{index}/_settings`; `settings::Update` parses the body and `IndexSettings::update` applies it.

## Asynchronous search (ADR 0320)

`crates/edgewit::async_search` keeps the searches that run in memory (`AsyncSearches`) and their results in
`<data_dir>/async_searches` (`kept`); `api` serves `_plugins/_asynchronous_search`. A submit makes the same
`search::prepared::Prepared` as `_search`, runs it in a task and waits for it; dropping the task stops the search.
`cluster::async_search` sends a request to the node that the id names, and `cluster::stats` fans the stats out.

## Workload management (ADRs 0410 and 0411)

`crates/edgewit-workload` knows what a group of searches is, which requests for one are refused, and who may run one more
search (`permits`); it has no IO. `crates/edgewit::workload` serves `_wlm` (`api`, `stats`; `cat::workload` the table) and keeps the
groups in `<data_dir>/workload.json` (`state`). `admission` reads the header of a request, holds or refuses the search and passes
the header on to other nodes; `permit` takes a place, from another node when the limit is shared (`between`). `jobs` runs
each search under an `edgewit-core::meter::Meter`, which `stop` and `breaker` feed, and stops those of a group past its limits.

`rules` serves `_rules`. A search without the header is put in a group by them: `admission::joined` gets the indices as the request
names them, and `edgewit-workload::matching` finds the group.

`pressure` is search backpressure (ADR 0449): it looks once a second at the parts in `jobs` and the whole searches that
`admission::Joined::list` enters, and stops those that `edgewit-workload::pressure` finds too expensive for a busy node.

`busy` is admission control (ADR 0450): `usage` samples the processors, the memory and the disk (`disks`) of the process twice a second, and
`refuse_search` (in `search::refusable`) and `refuse_write` (before a shard writes) answer 429 while they are past their limits.

### Top searches (ADR 0412)

`crates/edgewit::insights` serves `_insights/top_queries` (`api`, and `between` for the other nodes). A search runs through
`admission::Joined::run_noted`, which collects what its parts cost (`cost`): `workload::jobs` adds the meter of each part, and a
part on another node comes back in the header `x-edgewit-cost`. `top` keeps the highest of a window and of the one before, without IO.

With grouping on (ADR 0453), `shape` writes a search without its values when it ends, and `top` adds it to the record with the same
hash. `viewer` says whose searches a user sees. `history` looks every 5 seconds for windows that ended and writes their records to the
index of the day through the node's own API (ADR 0454); `history::read` finds them again.

### Searches as tasks (ADR 0413)

`tasks::search` lists a search while it runs: `run_noted` enters the whole, `workload::jobs` the part of each node, whose parent
comes in a header. `_cancel` raises the `edgewit-core::stop::Signal` of the task. `insights::live` puts wholes and parts of all nodes
together, `finished` keeps those that ended while somebody looks, `options` and `health` serve the other two requests.

## Index transforms (ADR 0321)

`crates/edgewit-transform` knows what a transform is, when it is due, what it searches and which documents it makes of
the answers; it has no IO. `crates/edgewit::transforms` serves `_plugins/_transform` (`api`, `listed`), keeps the
transforms and how far they are in `<data_dir>/_transform/transforms.json` (`store`), and starts those that are due on the
cluster manager (`job`). A run (`run`) sends searches and `_bulk` requests through the node's own API as the user who wrote
the transform (`internal::as_user`, as a run of a monitor does).

## Anomaly detection (ADR 0346)

`crates/edgewit-forest` is a random cut forest that says how odd each row of numbers is, equal to the Java library of
OpenSearch; it knows nothing of documents. `crates/edgewit-detector` knows what a detector is, what it searches, which rows
the answers are and what a result looks like; neither has IO. `crates/edgewit::detectors` serves
`_plugins/_anomaly_detection` and keeps detectors, jobs and tasks in `<data_dir>/_anomaly_detection/detectors.json`
(`store`). On the cluster manager, `job` starts what is due: `live` for one that watches, with its models in memory and
now and then in the index `.opendistro-anomaly-checkpoints`, and `past` for a look at old documents. `access` sends their
requests through the node's own API, as the user who wrote the detector.

**Forecasting (ADR 0511)** is the same with another `Purpose`. `crates/edgewit::forecasters` serves `_plugins/_forecast` and
hands most of it to `detectors`; its file is `<data_dir>/_forecast/forecasters.json`. A `Learner` is either a `Model`, which
judges rows, or a `Foreseer`, which says what comes after them. `trial` runs a forecaster once, `learning` has a model learn
from old rows, and `top_forecasts` asks the results for the series that will be highest or lowest.

## Index rollups (ADRs 0013, 0393)

`edgewit-core::rollup` parses and renders jobs; `rollup::jobs` keeps them and their state in `rollups.json`
(`atomic_file::write`, loaded by `Engine::recover`); `Engine::run_rollups` runs due jobs through `rollup::run`: `source`
finds what to read, `page` asks for buckets with a `composite` aggregation, `target` makes the index or adds the job to
its mapping, and the summaries go through `_bulk`. `crates/edgewit::rollups` serves `_plugins/_rollup`; `main` ticks the
scheduler every second. A search on rollup targets is rewritten once, by `rollup::search` before it is sent to the
shards (`crates/edgewit::search::rolled_up`), and then runs like any other. `aggs::weights` turns the hidden sums of
`rollup._doc_count` into the counts of the buckets while the shards' answers are put together.

## Aliases, templates and rollover (ADRs 0014, 0015)

`edgewit-core::alias` keeps aliases on their indices in the catalog (`IndexMeta.aliases`), resolves them in index
expressions and picks the write index; `template` holds composable index templates, applied when `PUT /{index}` or a
rollover creates an index; `rollover` checks the conditions and creates the new index and moves the write alias in
one `Catalog::transact`. `crates/edgewit` adds `aliases`, `templates` and `rollover`.

## Index State Management (ADR 0016)

`edgewit-core::ism` parses policies, keeps them and the managed indices in `<data_dir>/ism.json` and steps each
managed index once per `ism.job_interval_secs`, with `rollover` (of an alias or a data stream), `delete`, `snapshot` (ADR 0073), `force_merge` and those that
change the index in one step (`ism::actions`, ADR 0152) as the actions. `ism::rollover` judges when an index is due (ADR 0392). `crates/edgewit::sm_jobs` gives it the node's
own API for snapshots and force merges. `crates/edgewit::ism` serves `_plugins/_ism`.

## More search and document APIs (ADR 0017)

`edgewit-core::aggs::top_hits` and `search::collapse` run as searches per bucket or group; `delete_by_query` deletes
the matches of a query; `index_stats` counts what `_stats` reports. `crates/edgewit` adds `msearch` (`_msearch`),
`delete_by_query` and `stats`.

`search::one_shard` finds a shard's best hits, and `search::rescore` scores them again (ADR 0158). `search::named`
gathers the queries with a `_name` while `search::query` parses the body, and `search::annotate` adds
`matched_queries` and `_explanation` to the hits that are answered. `search::limits` checks the windows of a search
against the settings of its index.

`search::profile` runs a shard's part of a search again to time it (ADR 0183): `profile::clauses` puts a clock
(`profile::timed`) around every clause that `search::compile` makes, and `aggs::clocks` one on each aggregation.

`search::suggest` finds other spellings (ADR 0164). `suggest::words` reads the words of a field, `suggest::spelling`
finds those near a word, and `suggest::phrase` puts them together to texts. Each shard's entries travel with its
aggregation states, and `suggest::reduce` makes one answer of them.

`completion` turns a text of a `completion` field into terms (ADR 0166): `completion::forms` puts its words on a line behind
its context (`completion::contexts`),
and the weight and the text follow. `suggest::completion` reads them back: `scan` walks the term dictionary, `near`
follows a `fuzzy` prefix, and `best` keeps the texts that come first.

## Node and cluster APIs (ADR 0019)

`crates/edgewit::node` is the node's identity (config names plus ids from `<data_dir>/node.json`, which `node::claim` checks and stamps with this version before anything else opens `data_dir`, ADR 0134) and holds the
`cluster_settings::Store`; it is router state next to the engine. `nodes` answers `_nodes` and `nodes_stats` `_nodes/stats` (with `/proc` and `fs4` for the machine's figures), `cluster_settings`
`_cluster/settings`, `cat::cluster` `_cat/health`, `_cat/nodes` and `_cat/shards`, `cat::count` `_cat/count` and
`_cat/aliases`, and `mget` `_mget`. `config::cluster` checks the cluster keys; `config::env` reads OpenSearch's
variable names.

## Clustering (ADR 0022)

`crates/edgewit::cluster` runs a node of a cluster when `discovery.type` is `zen`. `cluster::launch` opens Raft
(`edgewit_cluster`), binds and serves the transport (`cluster::transport`, mutual TLS when `transport.tls.*` is set),
brings the catalog to the last applied state and spawns `cluster::discovery::run` (probe, bootstrap, join; on the
manager: uuid, own membership, live set) and `cluster::sync::run` (writes the published metadata files, reloads the
catalog, templates and cluster settings, drops deleted indices, and tells the engine its local shards through
`Engine::set_local_shards`). The API it returns is `cluster::route::router`: it classifies each request and runs it
here, on the manager (`as_manager` publishes the result with `sync::publish`), on the node of the document's shard,
split by node (`cluster::bulk`, whose `split` checks the whole body first), or on every data node; everything else is the single-node router built with
`app_in_cluster`, whose search handlers fan out through `cluster::search` (shard phase over the transport, postcard
encoded; reduce with `edgewit_core::search::partial`). Health and the `_cat`, `_nodes` and `GET /` handlers read the
`ClusterState` when the router state holds a cluster; `cluster::shards` gathers each node's shard statistics.

Replicas and the rest (ADR 0023): `edgewit_cluster::state::allocation` places primaries and replicas and fails over
to an in-sync replica. In `edgewit-core`, `shard::replica` gives a `Shard` a `Replicator` that receives each batch's
WAL records under the shard's order lock, applies records on a replica (`apply_replicated`), and takes or restores a
whole-shard snapshot, whose documents `shard::Operations` reads one by one (ADR 0475); `engine::shards` opens primaries and replica copies, and `engine::peers::Peers` lets jobs reach
the cluster (index sizes, a rollup's aggregations and writes, publishing). In `crates/edgewit::cluster`,
`replication` implements `Replicator` over the transport and runs the recovery loop that copies shards to replicas
not in sync; `mget` splits `_mget` by node; `stats` fans `_nodes/stats` out; `jobs` runs ISM and rollups on the
manager through `jobs::Gateway` (the `Peers` of a cluster node). `voting` answers the voting configuration exclusions,
and `tls::transport` builds the transport's mutual-TLS acceptor and client config. `security::certificates_api` lets
administrators through to `nodes::certificates`, which each node answers for itself, and renews this node's own;
`security::connection_api` describes the connection of a request, and `security::issue` gives tokens on behalf of its user
(ADR 0399).

Balance and replica reads (ADR 0024): `allocation` also settles and starts moves (`Copies::moving`), two at a time
by default, from the heaviest node to the lightest (`state::load`, ADR 0141), as the cluster settings in `state::balancing` say (ADR 0458). `preference` parses a search's `preference` and picks
a copy of each shard among a `Candidate` list; `cluster::search` plans with it and nodes search their replicas through
`Engine::copy_targets`. `Replicator::refresh` and `Shard::refresh_copies` carry a forced refresh to the replicas
(`cluster::replication::REFRESH`), and `active_shards` implements `wait_for_active_shards` with
`Replicator::active_copies`.

## Forwarding to OpenSearch (ADR 0129)

`crates/edgewit::forward` holds the API of the rules; `store` their file `forward.json`, with each index's position;
`target` the HTTP client of one configured cluster; `bulk` the lines of a `_bulk` and what its answer means; and `run`
the job, which reads pages of the change feed on the cluster manager or the single node. `security::on_behalf` checks
the user a rule keeps.

## Copying documents: by query, reindex, snapshots (ADR 0025)

`edgewit-core::matches` holds the documents a query matches on one shard, read from the searcher it ran on (ADR 0243).
`delete_by_query` rewrites (`Rewrite::Delete` or `Rewrite::Update`) those of this node's primaries that nobody wrote
since; `reindex` hands their sources, as their user may read them, in batches of `bulk::Operation`s to a writer, which is `bulk::execute` on a
single node and `Peers::bulk` (the cluster's `_bulk`) in a cluster. `snapshot::Repositories` keeps `repositories.json`
(published with the cluster's metadata) and checks locations against `path.repo`; `snapshot::store` reads and
writes a repository's files, on disk or through `edgewit-objectstore` (ADR 0068). `snapshot::layout` is a snapshot in
it: `snapshot.json`, and per shard a `.blobs.json` that lists the chunks of documents, which `snapshot::blobs` shares
between snapshots (ADR 0064); the global state sits beside them (ADR 0067). `snapshot::write_primaries` writes this
node's primaries under `Engine::with_snapshot`. In `crates/edgewit`, `snapshots` and `restore` are the APIs; `restore::restore_index`
creates an index (here, or through `Peers::create_index` on the manager) and writes a shard file back through the same
writer as `reindex`. In a cluster `cluster::copy` coordinates the two steps one node does alone: creating `_reindex`'s
destination, and describing a snapshot after every data node wrote its part (`snapshots::PART`).
`reindex::remote` (ADR 0136) reads from another cluster instead: `connection` checks the host against the allowlist,
resolves it once and speaks HTTP/1.1 to that address, `scroll` pages through the documents, and the batches go to the
same writer. The node that is asked does all of it.
`cluster::import` moves a single node's indices into the cluster: `prepare` snapshots them into `<data_dir>/import`
before launch, and `run` restores them once the node holds the cluster state.

## Dynamic mapping (ADR 0026)

Every write path calls `Engine::map_dynamic` (`engine::dynamic`) before it checks a document: under `dynamic: true` it
merges the fields `Mappings::dynamic_fields` finds into the catalog, or, in a cluster, sends them to the manager as
a `PUT /{index}/_mapping` through `Peers::put_mapping`, then writes with the index's new mappings.

## Sidecar ingestion (M17, ADR 0030)

`crates/edgewit-sidecar` is an example kept outside the workspace (its own `Cargo.lock`, built and tested only by
hand), a binary configured by environment variables (`config`). `main` picks the
source by subcommand and runs it until SIGTERM or SIGINT (`shutdown`). The sources share one path: `nats` (a durable
JetStream pull consumer) and `iggy` (a consumer whose offsets the Iggy server keeps, per partition, polled over TCP)
turn messages into `bulk::Doc`s with `_id`s from their broker position; `bulk` builds the `create` NDJSON and sorts
each item of the answer into delivered, retry or rejected; `edgewit` sends it with hyper and retries with backoff
(`backoff`) until every document is delivered or rejected, splitting a batch Edgewit refuses as a whole. Only then
does the source acknowledge the messages to its broker.

## Sidecar plugins (ADR 0051)

`config::plugins` parses `plugins.sidecars` into `Sidecar`s (name and `http://host:port`). `plugins::Sidecars` holds
them with a hyper-util client; `plugins::layer` sits inside `security::protect` and forwards a request whose path
`plugins::owner` gives to a sidecar, dropping credentials and hop-by-hop headers and adding `X-Edgewit-User` and
`X-Edgewit-Roles` from the `security::Caller`. `security::require` checks `plugins::action` for those paths instead of
`edgewit_security::action::classify`, through the names `Layer::with_plugins` gives it. `main::protect` wires both.

## Later features, and where they live

| Feature | `edgewit-core` | `crates/edgewit` |
|---|---|---|
| Users, roles, audit log, API keys, tenants (ADR 0032, 0040, 0076, 0089, 0091) | `restrict` applies `dls`, `fls` and masks; the model is in `edgewit-security` | `security` and its modules |
| Ingest pipelines (ADR 0042, 0043, 0153, 0154, 0157) | `ingest` | `ingest` |
| What pipelines and scripts did (ADR 0505) | `ingest::counts`, `painless::counts` | `nodes_stats`; `serve` counts the connections |
| Synonyms sets (ADR 0161) | `synonyms`, `catalog::synonyms` | `synonyms` |
| SQL and PPL (ADR 0046 to 0050, 0235, 0236, 0238, 0239, 0330 to 0332) | `sql`, `ppl` | `ql`, `sql`, `ppl` |
| Snapshot policies (ADR 0072) | `sm` | `sm`, `sm_jobs` |
| Tasks (ADR 0041, 0098) | `progress` | `tasks`, `cluster::background`, `cluster::tasks` |
| Remote clusters, search across them, replication (ADR 0085 to 0090, 0101) | | `remote`, `cluster::ccs`, `ccr` |
| Change feed (ADR 0074, 0088, 0171) | `changes`, `shard::feed`, `store::feed`, `search::among` | `changes`, `cluster::feed` |
| Segment replication (ADR 0100) | `shard` | `cluster::segments` |
| Remote-backed storage (ADR 0142) | `remote`, `shard::remote`, `engine::remote`, `settings::remote_store`, `snapshot::system` | `config::remote_store`, `remote_store` |
| Adaptive replica selection (ADR 0210) | | `adaptive`, `cluster::search::plan` |
| Weighted routing (ADR 0211) | | `weighted`, `health::awareness`, `cluster::search::plan` |
| Text statistics of every node (ADR 0213) | `search::statistics` | `cluster::search::dfs` |
| Zones out of service (ADR 0212) | | `decommission`, `cluster::decommission`, `cluster::discovery` |
| Nodes drained for a deployment (ADR 0405) | | `deployments`; `state::drain` in `edgewit-cluster` |
| Copies that only search (ADR 0144) | `shard::segments::mirror`, `settings::search` | `cluster::search_copies`, `scale`, `cluster::scale`; `state::search` in `edgewit-cluster` |
| Searchable snapshots (ADR 0143) | `searchable`, `engine::searchable`, `settings::searchable`, `store::schema` | `searchable`, `restore::searchable`; `state::searchable` in `edgewit-cluster` |
| Limits on searches and writes (ADR 0103, 0115, 0120, 0125) | `breaker`, `stop` | `pressure`, `search::pool` |
| Documents from a stream (ADR 0490) | `ingestion`, `settings::ingestion`, `bulk::stream`, `engine::ingestion` | `ingestion`: `readers` starts a `reader` for each shard, `batch` writes what it fetched; `edgewit-kafka` reads a partition |
| A stream in a cluster (ADR 0491) | `cluster::ingestion`, `ingestion::resumed` | The replicas keep how far the primary has read; the index keeps where it was told to go on |
| TLS and sign-in to Kafka (ADR 0492) | `settings::ingestion::secure`, `edgewit-kafka` | The parameters of Kafka's client as Edgewit reads them, and the secrets nobody is shown; `edgewit-kafka` has TLS, `PLAIN` and SCRAM |
| An index that reads Amazon Kinesis (ADR 0493) | `ingestion::position` | `ingestion::source` tells the two kinds of streams apart, `ingestion::kinesis` reads a shard, `outbound::aws` signs |
| Creating the index a write names (ADR 0124) | | `auto_create` |
| Data streams (ADR 0130) | `data_stream`, `catalog::streams`, `engine::data_streams`, `template::data_stream` | `data_streams` |
| Prometheus metrics (ADR 0081) | | `prometheus` |
| Metrics from devices (ADR 0175, 0190) | | `metrics`, which reads with `edgewit-metrics` and writes through the router it is in (`metrics::layer`) |

## Request path

`serve` (hyper-util auto builder: HTTP/1.1 + h2c on one listener, 30 s header-read timeout) → `limits::limit_body`
(413 over `limits.max_body_bytes`) → `pressure::layer` (429 for document writes over
`indexing_pressure.memory.limit`, ADR 0120) → `security::protect` (when `security.enabled`, the default) → `plugins::layer` (when
`plugins.sidecars` is set: `/_plugins/<name>` of a listed sidecar is forwarded to it, ADR 0051) → `app()` router →
handler (a search first waits for its place in `search::pool`, ADR 0125) → `render` (JSON, `?pretty`) or `OpenSearchError`. Unmatched paths and methods go to the router fallbacks in
`error`, which also return `OpenSearchError`. Nothing returns a plain-text or empty error body, except the 401 and the 413, which match OpenSearch's. A request
from another node goes through `app_in_cluster`, whose `pressure::primary_layer` counts and refuses forwarded writes
(ADR 0131).

## Startup path

The binary's global allocator is mimalloc 3 (`main.rs`, ADR 0029), which reads the page size at runtime.

`main` → `--version` short-circuit → `config::load(args, env)` (errors: stderr, exit 1) → `logging::init(level)` →
`tls_and_warnings` (the TLS acceptor, and warnings for an open node, cleartext passwords and readable key files; errors: stderr, exit 1) → `encryption::unlock` when `encryption.key_file` is set, which encrypts existing files first (errors: stderr, exit 1) → `Catalog::open(data_dir)` (errors: stderr,
exit 1) → `definitions::read_dir` and `apply` when `index_definitions_dir` is set (errors: stderr, exit 1) → `Node::load` (errors: stderr, exit 1) → in a cluster, `cluster::launch::launch`, which first moves a single node's indices aside (`cluster::import::prepare`; errors: stderr, exit 1) → `protect` loads the security files and creates the first `admin` (no user at all: stderr, exit 1) → bind `config.bind` → log `listening on <addr>` at info → spawn
recovery (`Engine::recover`; failure: stderr, exit 1) and the refresh, retention, rollup, ISM and snapshot management schedulers → serve → after serving stops,
`Engine::commit_all` (spec §3 D7).

## Models over the network (ADR 0340)

`crates/edgewit-ml` has the rules of `_plugins/_ml` without HTTP: `registry::Registry` (connectors, models, groups, tasks and what
one allows of another), `connector`, `template` (filling in `${parameters.…}` and `${credential.…}`), `predict::plan` (the requests of a
call) and `Plan::read` (its answers as `tensor::Output`s, through `pre`, `post` and `jsonpath`). `crates/edgewit::ml` serves it:
`store` keeps the `Registry` in `_ml/ml.json` (one of `cluster::sync::FILES`), `settings` checks URLs against the trusted ones,
`send` calls the servers through `notifications::connect::Connector` and `outbound::exchange`, which notifications use too, and
`predict::ask` is what other parts of the node call. `ml::train` lets the algorithms of `crates/edgewit-learn` learn from rows, which it
finds with a search of the caller, and `registry::trained` keeps the models. `crates/edgewit-find` searches documents in memory for `_ml` and
`_alerting`.

**How often a model is called (ADR 0373):** `edgewit_ml::limit` reads limits and counts requests, `controller` has those of the users, and
`ml::limits` holds the buckets of a node, which `cluster::sync` tells how many nodes share them.

**Models in chunks (ADR 0374):** `registry::uploads` says which chunks a model has, `ml::models::chunks` takes them, and `ml::local::chunks`
keeps them in an index and puts the archive together.

**Answers bit by bit (ADR 0375):** `edgewit_ml::stream` turns a call into one that is streamed and reads what comes (`sse`, `frames`).
`ml::stream` serves models and has the `Listener`, which `ml::agents::stream` and `ml::agents::run` tell what an agent does.

**Workflows that set things up (ADR 0430):** in `edgewit-flow`, `workflow` and `template` read what a request says, `graph` and `check` put
the nodes in order, `steps` lists the steps, `inputs` gathers what a step gets, `act` turns it into a request, and `change` finds what a new
template does again. `registry` has the templates and states, `cases` the templates that Edgewit brings. `edgewit::flow` is the API:
`store` has the file, `run` carries a workflow out on the cluster manager through the node's own API, and `remove` takes away what it made.

**Metrics of Prometheus (ADR 0513).** `crates/edgewit-datasource` knows, without IO, what a data source is, which PromQL a query becomes
and what the answers say. `edgewit-core::ppl::metrics` takes what PromQL can say from the front of a PPL query and makes rows of the
answer, on which the rest of the query runs as on the rows of a search. `crates/edgewit::ql::datasources` keeps the sources (`store`),
asks the servers (`client`) and answers the parts of PPL that need one (`metrics`); `ql::direct` serves `_plugins/_directquery`.

**What a node counts of its models (ADR 0371)** is in `edgewit_ml::stats::Counts`: `predict::ask`, `models`, `local::jobs` and
`agents::execute` add to it. `ml::stats` and `ml::profile` show it, and `cluster::stats` lays the answers of the nodes over each other.

**What a node counts of neural search (ADR 0372)** is in `edgewit-neural-stats`: `usage` says what a processor or a query is counted as,
`counts` keeps the counts and `answer` writes them down. Pipelines collect what ran (`ingest::processor::Env::used`,
`search_pipeline::State::used`), and `nodes::neural_stats::Counter` counts it. `cluster::stats` has each node tell all it knows, and
`nodes::neural_stats::joined` makes the answer of it.

**Vectors in writes and searches (ADR 0341).** The ingest processors `text_embedding` and `text_chunking` share `processor::texts`,
the fields that a `field_map` names; `chunker` cuts. A processor asks `ingest::models::Models`, which knows the answers or writes
down the questions. In `crates/edgewit`, `ingest::apply` runs a document until nothing is asked any more, `ingest::several` does so
for the operations of a `_bulk` together, and `ingest::models::Asker` asks. `neural_queries::layer`, outside users and roles, finds
the `neural` queries of a request (`search::neural::each`), asks `_predict` and puts `knn` queries in their place.

**Models inside Edgewit (ADR 0342).** `edgewit-encoder` turns a text into a vector: `package::unpack` takes the two files out of an
archive, `weights` reads the numbers (`onnx` through `protobuf`, `torch` through `pickle`), `tokenizer` cuts, `network` computes and
`pooling` makes one vector. In `crates/edgewit`, `ml::local::Local` keeps the models in memory within `ml.model_memory_mb`, loads
one when it is first called, and gives texts their turns; `local::jobs` registers and deploys beside the requests and writes what
became of it into the task; `local::files` has the files of this node, `local::download` fetches them from checked addresses. A
background task frees what the cluster no longer has.

**Hits ranked by a model (ADR 0343).** `search_pipeline::response::rerank` is a response processor that asks `ingest::models::Models`,
as an ingest processor does. `Pipeline::after` stops at a processor that waits and says where; `search::piped` in `crates/edgewit`
has `ml::asked` ask the models and goes on there. `edgewit-encoder`'s `ranker` runs a network on a pair of texts and then the head
that makes a score.

**Search by words that a model finds (ADR 0344).** `search::neural_sparse` reads the query (`parse`), takes its words from the query or an
analyzer, and `scorer` sums up what they weigh in the columns of a `rank_features` field, 4096 documents at a time. `features::path` is
where the index has a name. `prune` cuts weak words, for the ingest processor `sparse_encoding`, which is `text_embedding` with
another answer (`Makes`), and for `search_pipeline::request::two_phase`, whose note in the query `neural_sparse::part` reads. In
`crates/edgewit`, `neural_queries::asking` says what a `neural` and a `neural_sparse` query ask and where the answer goes. `edgewit-encoder`'s
`sparse` runs a network with the head that guesses words, and `lookup` only a tokenizer with a table.

**Ask a model anything (ADR 0345).** `inference` reads the options that the three `ml_inference` processors share, makes the body of a
`_predict` with the paths and templates of `edgewit-ml`, and finds the parts of the answer (`answer`). The processors themselves are in
`ingest::processor`, `search_pipeline::request` and `search_pipeline::response`. `Pipeline::before` stops at one that waits, as `after`
does, and `search::piped` goes on there. For such a search `neural_queries::resolved` asks for its `neural` queries after that.

**Security analytics (ADR 0423).** `edgewit-sigma` reads a Sigma rule (`rule`, `detection`, `condition`) into an `expr::Expr` and holds
a `document::Document` against it. `edgewit-siem` knows what a `Detector` is and which monitor of `edgewit-alerting` it becomes, and how
its findings and alerts are looked for (`find`). In `crates/edgewit`, `security_analytics` serves `/_plugins/_security_analytics`. Rules and
detectors are in `alerting::store`, `alerting::run` runs a `watch::Watch` as it runs a monitor, `alerting::documents` holds each new document
against its rules, and a `kept::Shelf` says which indices the alerts and findings are in. After a run, `security_analytics::correlate` asks
the correlation rules (ADR 0424) which findings belong together: `edgewit_siem::correlation` makes the searches and, from their
answers, the `Pair`s.

**Learning to rank (ADR 0347).** `edgewit-ltr` knows the elements of a feature store (`element`, `feature`, `set`, `model`), the
expressions of derived features (`expression`), the `normalizer`s and the `ranker`s, without IO. In `edgewit-core`, `search::ltr` has
the queries: `stored` is `sltr`, `inline` is `ltr`, and both become `ranked`, which scores all features of a document and then asks the
ranker; `logging` shows those scores, and `explorer` and `term_stat` count `words`. In `crates/edgewit`, `ltr` serves `/_ltr` with
ordinary requests to the node's own API (`internal`), and `indexed_shapes` reads the element of an `sltr` query, as the node itself,
and puts it into the query before the shards see it.

**Measuring search quality (ADR 0348).** `edgewit-relevance` counts, without IO: `sample`s of queries, ratings from `clicks`, the
`metrics` of hits, the `likeness` of two lists, the `variants` of a hybrid search and the `signature` of what an experiment used. In
`crates/edgewit`, `relevance` serves `/_plugins/_search_relevance`; its `store` asks the node's own API (`internal`) twice over: as the
node for the indices of the plugin, and as the user for what experiments search. `run` does an experiment in a task of its own.
For ratings by a language model (ADR 0349), the crate writes the `prompt`, reads the `answer` and puts what was `rated` together, and
`relevance::models` asks `_plugins/_ml` as the user. `schedules` keeps when experiments run in a file that the cluster shares, `job` runs
them on the cluster manager, and `stats` counts.
`edgewit-core` reads `ext.ubi` (`search::ubi`), and `ubi` in `crates/edgewit` takes it out of the search before other nodes see it and
writes the document when the answer is there, for `_search` and `_msearch`.

**Answers from documents (ADR 0350).** `search::generative` reads `ext.generative_qa_parameters`. `search_pipeline::response::rag` is a
processor that waits up to three times: for the conversation, for the answer and for the place where it is kept. Its `prompt` says what
the model is told, and its `provider` how the server wants it and where its answer is. In `crates/edgewit`, `ml::asked` grants those
wishes, the ones about conversations with `ml::memory`, which keeps them in two hidden indices with requests to the node's own API
(`internal`) and serves `_plugins/_ml/memory`.

**Agents (ADR 0351).** `edgewit-agents` has no IO: `catalog` lists the tools, `interface` says how a model is told about them and where its
answer calls one, `prompt` writes what the model reads, `chat` goes from an answer to the next call or to the end, `plan` from a step to a new plan, and `search`, `texts`
and `output` read a tool's parameters and write what it found. `edgewit-ml` keeps the agents (`agent`, `registry::agents`). In
`crates/edgewit`, `ml::agents::run` goes through the tools, `plan` lets another agent do each step, `tools` runs each as the user who asks, with requests to the node's own API,
`talk` keeps the conversation (`ml::memory::chat`), and `execute` answers at once or leaves the answer in a task.
For agentic search (ADR 0506), `edgewit_agents::planner` has the tool that writes a query and `searching` reads what an agent answers, `search_pipeline::request::agentic` in the core puts the query in the
place of the question, and `ml::agents::searching` runs the agent in between.

**Semantic fields (ADR 0510).** In the core, `mapping::semantic` reads the type and completes a mapping once the model is known, `ingest::semantic` embeds the texts after the pipelines, and `search::neural::semantic` says what a query
becomes on each index. In the server, `neural_queries::mappings` and `neural_queries::fields` ask the models for both, inside the security layer.
The MCP server (ADR 0352) lends the same tools to other programs: `edgewit_agents::mcp` reads and writes its messages, `edgewit-ml` keeps
what is served (`served`), and `ml::agents::server` answers.

**The memory of agents (ADR 0353).** `edgewit-agent-memory` has no IO: `container` and `config` read what a container is, `access` who may
use it, `kind` and `index` name its indices and write their mappings. `entry` reads what is added, `strategy` which facts to look for,
`learn` asks the model for them, `decide` has it compare them with the known ones and writes the changes, `find` writes searches and
`change` what a request may change. In `crates/edgewit`, `ml::containers` serves `_plugins/_ml/memory_containers` and reads and writes
with requests to the node's own API: `add` keeps something, `learn` goes on after the answer. `ml::narrow` holds a search to documents
that its user may see, for containers and conversations.

Memories run out (ADR 0370) by the rules in `retention`: `expiry` writes the queries for what is too old or too many, and `report` is what
goes or would go. `ml::containers::retention` serves `_retention/_dry_run` and `_retention/_execute`; its `sweep` walks through one container,
counting or deleting, and its `job` does that for all of them on the cluster manager (`Source::start_jobs`).

## Decisions

Each decision is a file in [`docs/adr/`](adr/), named after its number and subject. `grep -h '^# ' docs/adr/*.md` lists
their titles. 0051, 0089 and 0091 were each given to two decisions.
