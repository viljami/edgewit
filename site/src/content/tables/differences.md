| Area | OpenSearch | Edgewit |
|---|---|---|

| `dynamic: true` | maps new fields; `date_detection`, `dynamic_date_formats`, `numeric_detection` and dynamic templates tune it | maps new fields with the same types, on one node and in a cluster, and reads `date_detection`, `dynamic_date_formats`, `numeric_detection` and dynamic templates as OpenSearch does, `strict_allow_templates` and `false_allow_templates` included (see [Mappings](../../guides/mappings/)) |

| [Security analytics](../../guides/security-analytics/) | ships 2,200 rules; a rule is a query string, so what it finds depends on the mapping; `gt`, `lt`, `windash` and `cidr` on a `keyword` find nothing or too much; threat intelligence; `findings/correlate` also answers findings that only happened at the same time | you bring the rules; a rule is held against the document itself, so it finds what Sigma says (25.10.0); `findings/correlate` answers only what a rule links; a missing name or schedule is a 400 and not a 500 |
| ML Commons | runs models on its nodes and calls others through connectors; functions may be Painless; owners of models and connectors; a call shows the model as `DEPLOYED`; a request body that is not JSON is sent as it is | calls models [over the network](../../guides/models/) (22.0.0) and runs [small embedding models](../../guides/models-inside-edgewit/) of the kind of BERT (22.7.0), each node its own copy; the built-in functions, others are a 400; no owners, and `model_access_control_enabled: true` is refused; a call changes nothing about a model; a body that is not JSON is a 400 |

| Neural search | asks a model for each document, or for `batch_size` of them; `neural` on a node with the plugin; `skip_existing` compares whole lists | asks for all documents of a `_bulk` together, `batch_size` in a request (22.7.0); `skip_existing` compares each text, and finds documents of the node that runs the pipeline; `neural` in the filter of an alias, in a percolated query and in `filter_query` is a 400 |
| [`neural_sparse`](../../guides/sparse-search/) | searches large segments of `sparse_vector` fields approximately, as `method` and `method_parameters` say; refuses a vector without tokens once the index has one with some; the places that `_analyze` gives for `bert-uncased` count an emoji twice | searches `rank_features` (22.9.0) and `sparse_vector` fields (38.1.0) exactly, checks the parameters and uses only the `filter`; takes a vector without tokens; an emoji is one character |
| [Rank with a model](../../guides/reranking/) | one `rerank` with a model in a pipeline; a search without `ext.rerank`, or with `track_total_hits: false`, is a 500 | several (22.7.0); a search without `ext.rerank` is a 400, and `track_total_hits: false` works; equal texts go to the model once |
| [`ml_inference`](../../guides/ask-a-model/) | of several questions before a search one counts; two outputs that take the same part of an answer, or one to a hit and one to `ext`, break the answer; `one_to_one` mixes up the order of the hits | all count, all work, and hits keep their order (22.10.0); JSON paths with filters or slices are a 400 |
| [Answers from documents](../../guides/answers-from-documents/) | the model gets the first `message_size` messages of a conversation, the newest first; a hit without the field, a missing `llm_model` and an error of the model in a conversation are a 500; `inputs` has `\n` for a line break | it gets the latest ones, the oldest first; a 400 that says what is missing, and the error of the model in `error`; line breaks are line breaks. With security on, searches of conversations have no aggregations (23.5.0) |
| [Agents](../../guides/agents/) | a missing `question` and a text in place of JSON are a 500; a hit without a score has `NaN`, which is no JSON | a 400 that says what is missing; `null`; agents run each other at most 8 deep; a step of a plan has the usual prompt also for a model without `_llm_interface`. `ListIndexTool` also takes one name for `indices`, and an answer in a task has at most 256 KiB (23.5.0) |
| [Memory for agents](../../guides/agent-memory/) | the model can change any fact whose id it writes; a changed fact keeps its old embedding; filters of a search by meaning leave out some of the nearest facts; a memory shows through any container that shares its index; an addition without a namespace is a 500 | only facts that it was shown; a new embedding; as many facts as asked for; only through its own container; it is kept (23.5.0) |
| [Memories that run out](../../guides/agent-memory/#memories-that-run-out) | a run removes at most 50 000 for a limit by number; words go if their conversation began in another container that shares the index; a `Warning` header for limits on `sessions` without conversations | all that are too many; they stay while the conversation is there; no header (23.7.0) |
| [MCP server](../../guides/mcp-server/) | promises notices when tools change; a method that there is not is an error -32603; the `index` and `input` that a served tool is registered with are not used | promises only what it does; -32601, as JSON-RPC has it; they are used (23.5.0) |
| Vector search | builds a graph over each segment, held in memory, that finds most of the nearest vectors; with `faiss`, `k` for each segment of a shard | compares every vector (12.1.0), so it finds all of the nearest, `k` for each shard, builds nothing and holds nothing in memory; time grows with the number of vectors. With `mode: on_disk` it compares sketches first, and finds nearly all. `method`, `engine` and `index.knn.*` are checked and shown, and tune nothing. A vector may have multi-fields or be copied to a number field, where OpenSearch refuses the document (see [Vector search](../../guides/vector-search/)) |

| `nested` fields | each object a hidden document; `nested` queries match within one object | the same documents, `score_mode` and `inner_hits` (5.0.0), with the objects read from `_source` when a document has more than 64 of them, or was written before 19.15.0 and has an object with several numbers or keywords, so such a query that most documents may match is slower (text is found without `_source` in documents written since 19.13.0); text scores count objects as in OpenSearch (19.14.0), but documents on a shard of more than 10,000 that has some written before 19.13; outside of `nested` their fields have no value, as in OpenSearch, and `include_in_parent` and `include_in_root` give them one (15.0.0) |

| `index: false`, `doc_values: false`, `ignore_above` | a field with `index: false` is searched through its doc values, and not at all without those; `doc_values: false` refuses sorts and aggregations; `ignore_above` skips long values | the same, errors included (3.52.1), in every index created from 3.52.1 on; an older index keeps every value searchable until you reindex it (see [Mappings](../../guides/mappings/#fields-you-do-not-search)). |

| `norms`, `similarity`, `boost`, `index_options`, `index_phrases`, `index_prefixes`, `fielddata` | how words are indexed and weighed | the same (12.0.0), scores and errors included (see [How words count](../../guides/mappings/#how-words-count)). `fielddata_frequency_filter` is refused when it leaves words out, `index_options: freqs` on a `keyword`; `term_vector` is kept and changes nothing |
| `index.similarity` | your own formula for scores | the same (19.11.0), scores, explanations and errors included (see [Your own formula](../../guides/mappings/#your-own-formula)). `scripted` runs Painless (36.3.0), but no stored script. A change of `discount_overlaps` holds for the documents that are there too |
| `index.sort.*` | an index that keeps its documents in order | the same (19.12.0), errors included; `flat_object` is refused, and equal documents may change places in a merge (see [An index in order](../../guides/sorting/#an-index-in-order)). |

| `version` | `exists` finds a version only when the field has both `index` and `doc_values` | `exists` finds every document with a version (24.1.0); the rest is the same (see [Version numbers](../../guides/mappings/#version-numbers)) |
| `hll` | `fields` with such a field is a 500; an error about a sketch shows no value | `fields` shows the sketch as it was given; the error shows it too (25.1.0, see [Distinct counts](../../guides/rollups/#count-each-visitor-once)) |
| `constant_keyword` | read from the mapping, so a field added later applies to every document | indexed with each document (14.1.0): older documents get the value from their next write, such as `_update_by_query`. Sorts and aggregations read the value, not the name of the index |
| Language analyzers | 35 languages, most of them tuned with `stopwords` and `stem_exclusion` | `english` and `finnish` (3.54.0), `danish`, `dutch`, `hungarian`, `irish`, `norwegian`, `romanian`, `russian` and `turkish` (3.57.0), `armenian`, `basque`, `catalan`, `estonian` and `lithuanian` (3.58.0), `french`, `german`, `italian`, `portuguese`, `spanish` and `swedish` (4.0.0), `arabic`, `bengali`, `bulgarian`, `czech`, `hindi`, `indonesian`, `latvian`, `persian` and `sorani` (4.1.0), `brazilian`, `cjk`, `galician` and `greek` (7.1.0), and `thai` (9.0.0), with OpenSearch's own stop words. CI compares over 6,000 words of each language with a stemmer, and Chinese, Japanese and Korean text, with OpenSearch 3.10.1: every token, offset and position is the same. `thai` finds words with ICU's dictionary, OpenSearch with Java's: in 1,505 texts 85.5% of OpenSearch's words are the same. Since 9.0.0 an Armenian hyphen (`֊`) splits a word as in OpenSearch. A vowel sign with no letter before it is a token in Edgewit only, as is a half width sound mark with no katakana before it. `stopwords` and `stem_exclusion` work since 7.7.0. |

| Custom analyzers | `index.analysis` with 3 char filters, 15 tokenizers and over 50 token filters | the same (7.7.0), errors included, for the char filters, the tokenizers (all 15 since 12.2.0) and the token filters (see [Custom analyzers](../../guides/custom-analyzers/)), those that add words since 7.10.0; the rest is refused with a 400 when the index is created. Synonyms are in the index settings or in a [set](../../guides/custom-analyzers/#change-synonyms-with-a-request) (8.0.0), or in a [file](../../guides/custom-analyzers/#words-from-files) (19.8.0). Rules are refused that let words stand for each other more than 1,000,000 times, as one with over 1,000 equal words does. A `position_increment_gap` below 0, and a replacement that names a group its expression does not have, are refused with the definition; OpenSearch refuses the documents. An emoji cut in half is `�`. A text whose analysis takes more than 256 MB is a 400. So is a `multiplexer` that names itself, which ends the process of an OpenSearch node, or that holds more than 1000 filters (36.2.1) |
| Values that do not fit | `ignore_malformed` on a field or as `index.mapping.ignore_malformed`; `_ignored` names the fields | the same (8.0.0), errors included (see [One bad value](../../guides/mappings/#one-bad-value)). `term` and `match` on `_ignored` score 1.0; field-level security leaves hidden fields out of `_ignored`, and its users cannot search in it; `GET` shows `_ignored` before a refresh too |

| Fields that conflict with the mapping | the document is refused | the same; with `index.mapping.ignore_conflicts: true`, which OpenSearch does not have, the field is left out and the rest is indexed (8.0.0, see [Conflicts with the mapping](../../guides/mappings/#conflicts-with-the-mapping)) |

| `store: true` | a second copy of the value on disk | `stored_fields` shows the same values (24.0.0), read from the document; it takes no disk. Values that several fields copy to one come in the order of the fields' names |
| `_source` in mappings | fields left out are not on disk | the same answers (23.10.0), but the disk keeps the whole document, so nothing is saved there (see [Fields that answers leave out](../../guides/mappings/#fields-that-answers-leave-out)) |

| Metadata names | `_id`, `_source` and eight more are refused in a document and a mapping | the same (8.0.0, see [Upgrading to 8.0](../../project/upgrading-to-8/)); `_doc_count` is a field like any other |

| `hunspell` | the second stem of a word can have the first written over it: `oktat`, `oktatatás` for Hungarian `kioktatást` | `oktat`, `kioktatás`; an error about a dictionary says what is wrong with it (19.8.0) |
| Normalizers | `normalizer` and `split_queries_on_whitespace` on `keyword` fields | the same (7.12.0), errors included (see [Normalizers](../../guides/custom-analyzers/#normalizers)). When a normalizer changes its own output again, such as `a => aa`, the `inner_hits` of a `collapse` may be those of another value |

| `_id`, `_index`, `_seq_no` | fields to query, sort and aggregate on; an empty `_index` is a 503 | the same (14.2.0), errors included; an empty `_index` is a 400; `_seq_no` has values in every index made from 9.0.0 on, in an older one after you reindex it |

| `sort` | `missing`, `mode`, `unmapped_type`, `numeric_type`, `nested`; `_geo_distance` and `_script` | `missing`, `mode`, `unmapped_type` and `numeric_type` do the same (7.13.0), errors included, and so do `nested` and `_geo_distance` (14.7.0) and `_script` (36.1.0); a field that one of the indices lacks fails the search unless `unmapped_type` gives its type, where OpenSearch answers with the other indices' hits; the first hits by a number in `nested` objects are always the first, where OpenSearch 3.10.1 can leave them out unless `track_total_hits` is `true` |

| Highlighting | `fvh` cuts fragments at `boundary_chars`; `plain` counts boosts and may carry a cut over to the next text | cuts the fragments of `unified` and `plain` at the same places (22.0.0), `fvh` as `unified`; `plain` counts each word once and begins each text afresh. `offsets: true`, which OpenSearch refuses, adds the place of each marked word (9.0.0, see [Highlighting](../../guides/highlighting/)) |

| Highlighting long values | a value past 1,000,000 characters is a 400; `index.highlight.max_analyzed_offset` changes the limit | no limit until an index sets that one (14.11.0) |

| `terminate_after` with `top_hits` | both see the documents before the stop | the counts do; the best hit is that of the whole bucket |
| `top_hits` under `nested` | fails when hits sorted by a field show their score, and for `size: 0` | shows both (23.8.0); a hit has no `matched_queries`, and its `explain` is that of the document |
| `collapse` with `search_after` | `hits.total` and the aggregations miss documents before the value, and the group without a value may be missing | every match counts, and the group is shown (15.3.0) |
| `collapse` on `scaled_float`, `boolean`, `date`, `ip` and `wildcard` fields, or on several values | 400, or a 500 for several values | works; a document with several values is in the group of the least one |

| `_validate/query` with `rewrite=true` | the query as Lucene rewrites it for what the index holds | the query [as it is built](../../guides/how-a-query-is-read/), as with `explain=true` (19.2.0) |

| `explain` in a search | `_shard`, `_node` and `_explanation` in each hit | the same scores and steps (7.13.0); `_node` is `edgewit`, and the filter of an alias and the step for `indices_boost` are left out. Accepted without effect before |
| `_explain` and `explain` of a `bool` or a `nested` query | objects and documents are numbered together; an index with `nested` fields shows a filter on `_primary_term` or `_nested_path`; clauses that every document of a segment matches are left out | the clauses, filters and objects of OpenSearch's explanation (37.6.0), with the objects of each document numbered from 0 and without those filters |

| `profile` | the clauses, collectors, aggregations and phases of the search, each timed as it runs | the same structure and names (9.0.0), timed in two more runs, so the answer stays the same (see [Slow searches](../../guides/slow-searches/)); the words of a `match` are one clause, and an aggregation's time includes those inside it |

| `rescore` | scores the best hits of each shard again | the same scores, limits and errors (7.13.0); a negative `window_size` is a 400 instead of a 500 |

| `suggest` | `term`, `phrase` and `completion` | `term` and `phrase` with the same scores (8.1.0), `collate` with an inline query (14.7.0) or a stored template (37.5.0); `completion` with as many options as `size` asks for where OpenSearch drops some (8.3.0, `contexts` 9.0.0); a 403 for users whose roles hide documents (`dls`) |

| Named queries | `matched_queries` in each hit, with scores for `?include_named_queries_score` | the same (7.13.0); the body takes `include_named_queries_score` too, where OpenSearch ignores it. Accepted without effect before |

| Search windows | `index.max_result_window` and five more settings limit how much one search may ask for | the same limits, settings and errors (7.13.0); a pattern in `docvalue_fields` counts as one field, and `_reindex` and the by-query APIs are not limited |

| `script_fields` | Painless; one without a `script` is a 500 | the same (36.1.0); one without a `script` is a 400 |

| Encryption on disk | none; the file system or a cloud service encrypts | `encryption.key_file` encrypts everything in the data directory (7.14.0, see [Encryption on disk](../../guides/encryption/)). `encryption.repository_key_file` encrypts snapshot repositories of every type (8.2.0); `crypto_settings` of a repository is not read |

| Replicas | assigned to other nodes, searched like primaries | on one node: stored and reported unassigned (`yellow`). In a cluster: assigned, written synchronously and searched like primaries |

| Adaptive replica selection | a search without a `preference` reads the copies likely to answer first; a node asks another once for each shard | the same formula and `cluster.routing.use_adaptive_replica_selection` (11.0.0). A node asks another once for all its shards, so the times in `_nodes/stats/adaptive_selection` are for a shard; the list is empty on a node alone |

| Weighted routing | leads searches, `GET _doc` and `_mget` | leads searches (11.0.0); `GET _doc` and `_mget` read the primary. A weight of `NaN` or `Infinity` is a 400 |

| A node of a decommissioned zone | has no cluster manager and answers most requests with a 503 | passes requests on to the other nodes (11.0.0). A request that would leave no node to vote is a 400, and there is no `FAILED` status |

| Draining nodes for a deployment | a single node leaves new indices red; an attribute that is `null` is a 500 | a single node still takes new indices; such an attribute is a 400, and so is a drain while a node of an older version is in the cluster (25.11.0) |

| A node that dies during searches | the next copy of its shards is asked; a shard without one is in `_shards.failed` | the same (7.2.0), after looking for a copy for up to 2 seconds |

| A refresh that fails on a copy | in `_shards.failed`, with the failure's status; a failed primary counts its replicas as failed too | the same (7.2.1), but each copy is counted by its own result; copies on a node that does not answer fail with a 503 |

| Shard balance | copies weighed in all and per index, with settings for the weights, how many copies move and where primaries go | the same (30.1.0), without limits on recoveries. Primaries are spread by moving primaries only. `total_shards_per_node` limits what a node takes (7.9.0) but not a single node outside a cluster, and neither do `index.routing.allocation.enable` and `index.routing.rebalance.enable` (23.4.0) there; no limits on primaries alone, which OpenSearch has with remote storage |

| Transport | OpenSearch's binary protocol on 9300 | HTTP on 9300, mutual TLS with `transport.tls.*`; nodes talk only to Edgewit nodes |

| Reindex destination | created with dynamic mappings | created with its template and the first source index's mappings; from a remote, as in OpenSearch |

| Reindex from a remote | reads from Elasticsearch 0.90 on; an allowed name may lead to any address | reads from Elasticsearch 7 on; an allowed name that leads to the node's own machine or link is refused unless the address is allowed too; `source.sort`, `source.slice` and `dest.version_type` are refused, and errors within `source.remote` leave out `[line:column]` |

| Snapshots | incremental copies of Lucene segment files; restored documents keep their versions | incremental copies of the documents in chunks shared between snapshots, restored through indexing, so `_version` starts again at 1; OpenSearch's snapshots cannot be restored into Edgewit, nor Edgewit's into OpenSearch; ISM policies and rollup jobs are not part of the global state; a restore that fails deletes the indices it began, where OpenSearch leaves them red (10.0.0); a read-only repository whose directory is missing is not registered, where OpenSearch answers with an error and registers it (32.0.0); `compress` is accepted and changes nothing; repository credentials come from environment variables, not from client settings or a keystore; in a cluster an `fs` repository must be a directory every node sees at the same path |

| Routing | `_id` or a custom `routing` value | the same, with `_routing.required` (3.45.0); scroll and point in time follow `routing` and `preference` (7.1.0); `_delete_by_query`, `_update_by_query`, `dest.routing` in `_reindex` and, on a single node, pipelines take it (7.6.0); `routing_partition_size` and `number_of_routing_shards` (7.9.0); queries on `_routing` and alias routing (7.9.0). A query on `_routing` scores 1.0, where OpenSearch uses BM25, and finds documents written before 7.9.0 once they are written again |

| Cluster settings | change the cluster's behavior | a [common subset](../../guides/configuration/#cluster-settings) works, `cluster.blocks.*`, `action.destructive_requires_name`, `cluster.max_shards_per_node` and the two `cluster.routing.*.enable` settings since 6.0.0, the limits of searches, `_cat` tables and pipelines and the defaults of new indices since 28.0.0; the [speed and number of shard copies](../../guides/clustering/#copies-that-spare-the-cluster) since 32.0.0; any other is refused. In a cluster, transient settings outlive a restart of all nodes; a restore past the shard limit there answers `i_o_exception`; and `POST /_aliases` on a read-only cluster answers without the indices' names |

| `search.allow_expensive_queries: false` | refuses an alias with an expensive filter; an aggregation's filter is a 500 | refuses the searches through that alias; an aggregation's filter is a 400 (19.6.0) |

| `requests_per_second` in a cluster | every slice gets an equal part of the rate | every data node gets one (25.3.0); a node that finishes early leaves its part unused. `slices` changes nothing |

| Index blocks | `index.blocks.*`; a write block makes `_delete_by_query` and `_update_by_query` list each document under `failures` | the same blocks and errors (7.9.0), but these two requests answer with one error; the flood-stage block `read_only_allow_delete` also lets deletes of documents and changes of metadata through |
| `_clone`, `_split`, `_shrink` | link the source's files into the new index; to shrink, one node needs a copy of every shard | copy the documents (7.9.0), so `_version` starts at 1 and there are no `index.resize.source.*` settings; the shards may be on any node; a source with a `read` block is refused, and a missing one is a 404 instead of a 500 |

| Hidden indices | `index.hidden` makes wildcards skip an index; `expand_wildcards` picks open, closed and hidden indices | the same (3.56.0; `closed`, `hidden` and `none` without `open` since 12.0.0) |
| Exclusions, `logs-*,-logs-old` | leave `logs-old` out; `DELETE /_data_stream` passes over them and deletes it too | leave it out everywhere (23.9.0) |

| Closed indices | `_recovery` shows them; `_validate/query` checks nothing when it names one | `_recovery` leaves them out; `_validate/query` checks the open ones |

| Index settings without effect | `index.codec`, `index.translog.durability`, `index.translog.sync_interval`, `index.priority`, `index.append_only.enabled`, `index.max_refresh_listeners` and 61 more, such as `index.gc_deletes` and all of `index.merge.*` and `index.store.*`, tune storage, caches, recovery and limits | accepted, checked and shown, but change nothing: every write is synced before it is acknowledged, whatever `translog.durability` says; `append_only.enabled: true` is refused (3.49.0; the 61 since 20.1.0) |

| Index settings that change answers | `index.write.wait_for_active_shards` also makes the creation of an index wait up to 30 seconds and answer `shards_acknowledged: false` | writes wait for the copies (20.2.0), the creation answers `true` at once |
| Slow logs | searches and writes above `index.search.slowlog.threshold.*` and `index.indexing.slowlog.threshold.*` go to files of their own, as text and JSON | the same lines (20.1.0) in the server's log on stderr, whatever `log.level` is; `source` is the body as sent; `_count` is not logged. `cluster.search.request.slowlog.*` (28.0.0) logs whole requests, `_count` too, with all the time as that of `query` |

| Log levels and the request log | `logger.<name>` takes any name; the log of requests ends with `success [true]` and has the `X-Opaque-Id` | since 30.0.0 `logger.*` takes `_root`, `org.opensearch`, `org.opensearch.http.HttpTracer` and Edgewit's own [modules](../../guides/following-a-request/#change-the-level-while-the-server-runs), and another name is a 400; the line ends with the time that the answer took, and has the `X-Request-Id` too |

| Query size | at most 1024 clauses (`indices.query.bool.max_clause_count`) in one `bool` and in the whole query, and 65,536 values in one `terms` (`index.max_terms_count`) | the same limits, settings and errors (3.47.0), counted over the whole query (3.54.0); clauses that OpenSearch drops because of a shard's values count, and the last word of a `match_phrase_prefix` counts as one instead of as the terms it expands to |

| `fuzziness` | each word finds the terms near it, scored with the largest document frequency among them | the same terms and scores (3.55.0); a term that two words of one query find at different distances scores with each word's own frequency, where OpenSearch's choice changes when it restarts |

| [`rewrite`](../../guides/ranking-by-parts-of-words/) | `top_terms_0` fails with a 500 when a word matches | finds nothing (18.0.0) |

| `intervals` | a `match` whose text has no words fails the shard inside `all_of`; an alias finds nothing; filters may be a `script` | such a `match` finds nothing; an alias finds what its field finds (15.4.0); a [`script`](../../guides/scripts/#choose-words-and-places) runs too (36.3.0) |

| `span_term` on a number, a date, an address, a flag or `_id` | an error that names a Java class, or a 500 about positions | a 400 that names the field and its type (16.1.0) |

| `span_gap` | outside `span_near` a 500, and alone in one a `NullPointerException` | outside `span_near` a 400 that says so; alone in one, it finds nothing (16.1.0) |

| `combined_fields` | an alias finds nothing | an alias finds what its field finds (16.2.0) |

| `more_like_this` | the `plain` highlighter marks the chosen words when `min_doc_freq` is 1 | no highlighter marks them, as with OpenSearch's `unified` one (16.3.0) |

| `more_like_this` with a document that has no `_index`, on several indices | also before a refresh | once the document is refreshed (16.3.0) |

| `more_like_this` without `fields`, for a document with a `routing` | the `routing` is one of its words | it is not (16.3.0) |

| `more_like_this` with `nested` fields | how rare a word is goes by documents and objects | by documents outside `nested`, and inside it in a shard of more than 10,000 documents; otherwise by objects (16.3.0) |

| a name given twice in a JSON object | a 400 with the byte offset | the same, with line and column (17.0.0) |

| `terms` with values from documents | `store: true` reads the stored field, and is a 500 without one | it reads the `_source` (17.1.0) |

| `terms` with values from the hits of a query | as many hits as `index.max_terms_count` and `index.max_result_window` of their index allow | `index.max_result_window`, and 65,536 at most (17.1.0) |

| Regular expressions | at most 1000 characters (`index.max_regex_length`) in a `regexp` query, a `query_string` and the `include` and `exclude` of a `terms` aggregation | the same limit, setting and error (3.51.0; `terms` 7.13.0). `max_determinized_states` allows larger ones (33.0.0), and refuses none below its default of 10,000 |

| `boost` below 0 | a 400 that writes the whole query | a 400 that names the query (10.0.0) |

| Mapping limits | 1000 fields, 20 levels, 50 `nested` fields, 10,000 `nested` objects per document (`index.mapping.*.limit`) | the same limits, settings and errors (3.52.0); an index from an older release that is over a limit keeps working and refuses only new fields; restored indices and followers get limits that fit them; no `ignore_dynamic_beyond_limit` |

| `include_defaults` in `GET _settings` | every index setting with its default | the settings Edgewit has (3.51.0) |

| Memory of writes | indexing pressure: document writes in flight past `indexing_pressure.memory.limit`, 10% of the JVM heap, get a 429 `rejected_execution_exception` | the same setting, default, error and `_nodes/stats/indexing_pressure`: 10% of the node's memory, or of its container's limit. The body's bytes count. In a cluster the node that holds the primary counts and refuses too, per item of a `_bulk` (5.1.0); what replicas write is neither counted nor refused (3.58.0) |

| Many searches at once | `thread_pool.search.size` searches of a shard run, `thread_pool.search.queue_size` more wait, and further ones are refused: a 429 `search_phase_execution_exception` when every shard refuses, else a 200 with failed shards | the same settings, defaults, error and `_nodes/stats/thread_pool`, for `search` only. A search counts once, whatever its shards, and is refused whole. A new queue size takes effect at once, not after a restart. `cluster.thread_pool.search.size` is not recognized. In a cluster every node refuses, the next copy of the shard is asked, and shards that every copy refuses count as failed (4.1.0, between nodes 7.5.0); a refused page of a scroll or a point in time is a 429 for the whole page |

| Memory of a search | circuit breakers: a search that would keep too much fails with a 429 `circuit_breaking_exception` (`indices.breaker.request.limit`, 60% of the JVM heap) | the same settings, errors and `_nodes/stats/breaker`: 60% of the node's memory, or of the limit of its container, or of half that of its process; sizes are estimates (3.48.0). `in_flight_requests`, `fielddata` and `parent` since 30.1.0: the parent adds up the others (70%) and does not read the process's memory (95% of the heap), and a full `fielddata` ends the cache and fails no search. `_msearch` and `_mget` count their answers too: an item without room is a 429 in its place (11.0.0). |

| Size of a document's copies | no limit | what `copy_to`, `fields`, `index_phrases` and `index_prefixes` make of a document may take 32 MiB, and 4 times its own size besides; more is a 400 (12.0.0) |

| No cluster manager | requests wait for one up to `cluster_manager_timeout` (30 seconds), then fail with a 503 `cluster_manager_not_discovered_exception` | the same wait and error for changes (3.52.0); `_cluster/health`, `_cat` and other reads of the cluster state answer at once with what the node knows; changes through the security API do not wait; a write that adds a new field does not wait either and fails with a 503 `cluster_block_exception`, so clients send it again (4.1.0, a 400 before) |

| [Asynchronous search](../../guides/long-searches/) | a search that runs shows the shards that are done, and is in `_tasks`; results are in an index of their own | a search that runs shows how long it has run, and `DELETE` stops it (22.3.0); a result is on the node that ran the search. `search_pipeline` in the URL is applied, which the plugin ignores |

| [Anomaly detection](../../guides/anomaly-detection/) | a detector that cannot be is a 400 or a 500, `_preview` looks at a sample of the intervals, and each entity is a task of its own in a look at old documents | such a detector is a 400, `_preview` looks at every interval up to 10,000, and a look at old documents is one task (23.0.0) |
| [Forecasting](../../guides/forecasting/) | a trial ends 10 seconds after it began or later, and `_topForecasts` takes the results of other forecasters too | a trial ends when its forecasts are written, and `_topForecasts` takes those of the forecaster asked (38.0.0) |
| [Learning to rank](../../guides/learning-to-rank/) | features in Painless; a RankLib model with too many features fails when it ranks; `term_stat` counts words by segment; anyone may read and delete in a feature store | no Painless; such a model is refused when it is stored; `term_stat` counts by shard; reads and deletes take a permission (23.2.0) |
| [Search experiments](../../guides/search-experiments/) | a wrong value is a 500; a judgment or an experiment that cannot be done may stay `PROCESSING`; the words of a query go into the search as they are; a kept search without `object_id_field` has internal numbers of its hits | a 400; the status `ERROR`; the words are escaped; the `_id`s of its hits (23.3.0) |
| [Ratings by a language model](../../guides/search-experiments/#ratings-by-a-language-model) | a prompt's tokens are counted with the vocabulary of one family of models; `stats` adds up all nodes | tokens are estimated; `stats` counts on the node you ask (23.3.0) |
| [Rollups](../../guides/rollups/) | metrics are `float`, so 29.8 comes back as 29.799999237060547; a document with two dates in one hour counts twice; an average of a day of hourly summaries is a 500 in 3.10.1 | metrics are `double`; such a document counts once; averages work in every bucket (25.0.0); months can be made of days, which 3.10.1 refuses (34.0.0). A search over a rollup index and an ordinary one together is refused |

| [Transforms](../../guides/transforms/) | `_doc_count` in a target document counts as that many documents; an empty metric is `"NaN"`; `_stop` lets a run end; an unknown time zone is a 500, and an unknown interval gets no answer | `_doc_count` is a field, sum `transform._doc_count`; an empty metric is `null`; `_stop` ends the run; both are a 400 (22.5.0). The rights to the source and the target are checked when the transform is written too |

| Time of a search | stops at `timeout` or `search.default_search_timeout` and answers what it found with `"timed_out": true`; is cancelled when the client leaves | the same (3.53.0), with an exact clock instead of one that moves about every 200 ms; a pattern that expands for too long also answers `"timed_out": true`, not a 500; the default does not apply to `_count`, whose answer cannot say that it is partial. `cancel_after_time_interval` fails the search in both (23.8.0) |
| `phase_took` | the time of each phase | all of it as `query`: a shard finds and shows its hits in one step (23.8.0) |

| Write to a missing index | creates it, as `action.auto_create_index` allows | the same, with the same template, setting and errors (4.0.0); in a cluster a write that is refused as a whole may leave an empty index, and only a persistent setting applies on every node |

| Going back to an older release | refuses to start: "cannot downgrade a node from version [X] to version [Y]"; `opensearch-node override-version` overrides it | the same refusal, for any newer version (6.1.0); overridden by [editing `node.json`](../../guides/upgrading-a-cluster/#going-back) |

| Names of an alias request | also as query parameters, `PUT /_alias?index=a&name=b` | in the path or the body; as query parameters they are refused |

| Aliases of data streams | a 404; only a template can give backing indices an alias | `_aliases` and `/{stream}/_alias/{name}` take a stream, beside indices too (8.1.0) |

| Data streams | `_data_stream_timestamp` in a mapping | the same answers and errors (6.1.0), without it; an action `{}` in `_modify` is a 400 where OpenSearch answers 500; under `cluster.blocks.read_only`, `GET /_data_stream` answers where OpenSearch refuses it; a cluster refuses streams until every node runs a release that has them |

| Conditional writes | `if_seq_no` and `if_primary_term`; a document keeps the primary term of its last write | the same parameters and errors (3.50.0); a document shows its shard's present primary term, so a condition read before a failover or a move of the primary conflicts once: read the document again |

| `retry_on_conflict` | an update that lost a race is tried again | accepted (3.50.0); a document's updates run one after the other, so an update never loses a race |

| `_bulk/stream` | needs a plugin and `http.type: reactor-netty4`; reads each HTTP chunk on its own and drops an action whose document comes in the next one; `batch_size` counts chunks | works as installed; reads lines across chunks; `batch_size` counts operations (25.11.0) |
| `_upgrade` | counts each primary twice among the `successful` copies | counts it once (25.11.0) |
| Failed `_bulk` | refuses all of it | keeps the batches written before the failure (a batch is 1000 operations or 4 MiB), because bodies are streamed. A cluster reads the whole body first, so it refuses all of a malformed one (7.2.3) |

| OpenTelemetry metrics | through Data Prepper, into `metrics-otel-v1` | `/_otlp/v1/metrics` takes them, into a data stream of that name with the same fields, without those that are empty; no gRPC, logs or traces (10.0.0) |

| Prometheus remote write | through Data Prepper, which puts a histogram's series together per request | `/_prometheus/api/v1/write` takes it, a document for each sample; no PromQL (10.0.0) |

| `cardinality` past `precision_threshold` | HyperLogLog++ with bias tables | a sketch of the same size read with Ertl's estimator: the same accuracy, a slightly different number |

| `terms` across indices or shards | may report a count error bound | exact counts, `doc_count_error_upper_bound` is always 0 |

| Errors | malformed JSON and the syntax of a `query_string` are explained in the words of their Java parsers | malformed JSON gets Edgewit's own message, a `query_string` that does not parse has no `caused_by`; other refused queries name [every cause](../../guides/how-a-query-is-read/#a-query-that-is-refused) (19.19.0), and so do [templates](../../guides/index-templates/#a-template-that-is-refused), settings and mappings (20.0.0) |

| JSON strings | a lone surrogate escape (`\uD800`) in a string is accepted | refused as invalid JSON, a `mapper_parsing_exception`, because Edgewit does not store invalid Unicode; an invalid UTF-8 byte in the body is refused by both |

| Unknown route or method | a plain string error | the structured error shape, with OpenSearch's wording in `reason` |

| Filtered `_source` | keys in document order | keys sorted |

| `cutoff_frequency` in `match` and `multi_match` | deprecated: words more common than this count only when a rarer one matches | accepted, no effect |

| `query_string` | Lucene's classic syntax, regular expressions and fuzzy terms included | the same syntax, `/regex/` and `term~` included; the same documents match, scores can differ where Lucene rewrites a query differently; `ts:>"2026-01-01"`, `ts:>10:30` and `ts:>now/d` are read as bounds, which OpenSearch refuses or takes for further clauses |

| `exists` with `*` | a 400, for a field of OpenSearch's own (`_feature`) | every document (12.0.0) |

| `simple_query_string` | `+` and `\|` that change 1,000 times end the process | a 400 past 1000 changes or nested groups (7.0.0) |

| `GET /_prometheus/metrics` | the exporter plugin's every gauge, the whole cluster's index statistics | the gauges Edgewit has figures for (no JVM, thread pool or cache gauges); index statistics of the shards on the scraped node; the plugin's settings are not read |

| `_cluster/stats` | JVM, network and cache sections | left out, as Edgewit has neither a JVM nor those caches; `packaging_types` is `edgewit` (7.7.0) |

| Request cache | a second request like one that is running waits for it; a disk tier; `indices.requests.cache.expire` | both search; memory only (32.0.0) |

| `_stats`, and the columns of `_cat/indices`, `_cat/shards` and `_cat/nodes` | what its caches and its Java heap hold | zero for the caches Edgewit has not; the heap is what the `parent` circuit breaker counts, `jdk` is empty (31.0.0). A refresh adds to `flush.total`, and a request by query counts one search for each shard |

| `_nodes/hot_threads` | Java threads with their stack traces, by time on the processor, waiting or blocked | the threads of the operating system by time on the processor, without stack traces; `type` `wait` or `block` is a 400 (25.4.0) |

| `_nodes/usage` | counts the requests of plugins too | not those under `/_plugins`, nor Edgewit's own (25.4.0) |

| [Scripts](../../guides/scripts/) | Painless and `expression`; an endless recursion ends the process; two updates of a document at once conflict; a `noop` with `_source` shows what the script had changed; a deletion with a filter in `_source` is a 500; an index past the values of a field names the length of an array | Both; Painless in updates, copies and pipelines (35.1.0), searches (36.1.0), aggregations (36.2.0), similarities, token filters and `intervals` (36.3.0); each run has 10 s, 64 MB and calls 500 deep; updates never conflict; a `noop` shows the stored document; such a deletion is a 200; such an index names the number of values; users with masked fields run no scripts in searches; no `BigDecimal` and `java.text` |

| [Scripts in aggregations](../../guides/scripts/#compute-over-many-documents) | Painless and `expression`; a `composite` source counts a document once for each value | Painless (36.2.0) and `expression` (37.0.0); a `composite` source counts a document once for each bucket |

| `rare_terms`, `geohash_grid`, `geotile_grid` and `geohex_grid` | approximate: a filter may miss a rare value, and `shard_size` cells of each shard are added up | exact; `precision` of `rare_terms` and `shard_size` have no effect (13.0.0) |

| `variable_width_histogram` | puts metrics into the wrong buckets when a shard's first numbers are not sorted | the metrics of a bucket are those of its documents; `top_hits` inside is a 400 (13.0.0) |

| `significant_terms`, `significant_text` | `bg_count` counts the objects of deleted documents until they are merged away; values with equal scores come in no set order; a 500 for a date with a `format`, for `missing` on a `keyword` and for the words of a field that no index maps | `bg_count` counts the documents and objects the user may see; equal scores in the order of the values; a result in place of the 500 (13.0.0) |

| `sampler` under `terms` | on each shard, buckets past the first `size * 1.5 + 10` are left out, their documents too | every bucket is counted; those past the first `size * 10`, at least 1,000, have no sample (13.0.0) |

| `auto_date_histogram` with `minimum_interval: year` | a 500 | works (13.0.0) |

| `histogram` or `date_histogram` of a range without an end | does not answer again until the node is restarted | a 429 at once; `hard_bounds` end the range (14.0.0) |

| `hard_bounds` with only `min` or only `max` in `date_histogram` | a 500 when the query finds every document | works (14.0.0) |

| `value_type: string` on dates, booleans, places and ranges | a 500 without a reason for dates, booleans and any `format`; the stored bytes as keys for places and ranges | a 400 that names the field (21.0.0) |
| `hdr` in `percentiles` and `percentile_ranks` | a 500 for a negative value, and for values too far apart | a 400 that names the negative value; any two values fit (23.6.0) |
| `bucket_sort` in a `geohex_grid` | has no effect | sorts and cuts the buckets, as in the other grids (22.8.0) |
| `geotile_grid` in a `composite` | a document with two places in one tile counts twice in it | counts once (19.4.0) |

| `composite` pages of days | a page after the last day is a 500; with `order: desc` the second page starts with the first days again; with a `format` such as `yyyy` the pages never end | an empty page after the last day; the days before; after all days of that year (18.0.0) |

| [`matrix_stats`](../../guides/aggregations/#do-two-numbers-go-together) | a 500 when no document has the fields | `"doc_count": 0` (24.1.0) |
| `bucket_sort` in a keyed aggregation | the buckets of the JSON object in the order of the sort | in the order of their keys; `from` and `size` cut as in OpenSearch (7.13.0) |

| `min_doc_count: 0` in `terms` | shows every value of the field, also through an alias with a filter | through such an alias, and for a user whose role filters documents, only the values of the documents they can see (7.13.0) |

| `track_total_hits` below -1 in the body | fails when the shards' answers are joined | a 400 with the reason that OpenSearch has for the URL (23.0.0) |

| `fuzzy`, `exists` and `match_phrase_prefix` on a `derived` field | find nothing | find the values that the script gives (37.2.0) |

| `error_trace` | each error has the Java stack in `stack_trace` | the first line of it: index, class, reason and causes (19.1.0) |

| "did you mean" for a parameter in the URL | suggests what the route has read so far, such as `format` for `formt` anywhere | suggests what the route takes (19.5.0) |

| `format` | `yaml`, `cbor` and `smile`, in the order of the fields as they were written | `yaml` (27.0.0), with the fields in the order of the alphabet, as in Edgewit's JSON; `cbor` and `smile` are a 400 |

| `<` and `>` in the URL | taken as they are, as in `wait_for_nodes=>=3` | a 400 unless written as `%3C` and `%3E`; `ge(3)` works |

| Parameters of the URL that Edgewit refuses | `detailed` in `_cat/segment_replication`; `wait_for_completion=false` in `_open` | a 400 that names the parameter, because they would change what happens |

| `source` in the URL | YAML, CBOR and Smile too; empty is a 400 | JSON only; empty is no body (19.1.0) |

| Groups of searches (`stats`) | no limit | a shard counts 1,000 groups (19.1.0) |

| `_field_caps` with an `index_filter` | each shard's dates are compared with a `range` | the dates of the whole index are (22.11.0) |

| Regressions whose weights grow beyond all numbers | the model answers `NaN` | a 400 that names `learning_rate` (34.1.0) |

| [k-means](../../guides/learn-from-rows/) | begins anywhere: the numbers of the groups, and sometimes the groups, change from one request to the next | begins the same way each time and counts groups by their first row, so the same rows get the same answer (34.1.0) |

| [Forests on rows](../../guides/learn-from-rows/#what-differs-from-opensearch) | begin at random; `fit_rcf` counts the time between rows | give the same rows the same scores; `fit_rcf` counts the order of the rows only (34.1.0) |

| [`anomaly_localization`](../../guides/learn-from-rows/#find-the-groups-behind-a-change) | estimates the groups of the first stretch of time; a 500, or no answer, without `aggregations`, `min_time_interval` or `num_outputs` | counts every group; a 400 that names what is missing (34.1.0) |

| PPL's [`ml`](../../guides/learn-from-rows/#learn-inside-a-query) | ignores the documented `centroids`, reads `centroid`, and ignores unknown arguments | takes both names and refuses unknown arguments (34.1.0) |

| Trained vector models | learn clusters and codes from vectors, in the background, one at a time; others are refused meanwhile | learn nothing, as every vector is compared: `model_blob` is empty, a model is `created` or `failed` when the answer to `_train` comes, and other trainings wait (25.9.0) |
| `_cluster/allocation/explain`, `_cluster/reroute` | allocation ids, shard sizes, `retry_failed` | no `store` or `allocation_id` in explain, shard sizes count as 0, `retry_failed` does nothing |

| Uploads of maps | a pipeline is stored for each upload and deleted afterwards; `data` without a feature leaves an empty index; `metrics` of the statistics lists every upload | no pipeline is stored; an upload that is refused makes no index; `metrics` lists the latest 1000 of each node (25.7.0) |
| Datasources of `ip2geo` | also read from `file:` addresses; an address that cannot be read is a 500; `_settings` with a manifest without `valid_for_in_days` is a 500 | only from `http` and `https`, and never from link-local addresses; an address that cannot be read is a 400; `_settings` takes such a manifest; `processor.cache_size` changes nothing (25.7.0) |
| One document into many | a pipeline gives one document for each it gets | the [`split_document`](../../guides/ingestion/#one-document-into-many) processor (9.0.0). OpenSearch refuses a pipeline that has it |
| An index that [reads a stream](../../guides/reading-from-kafka/) | a message without `_id` gets a new one each time it is read; with `drop`, any failure is given up after three tries; `_state` with a wildcard or an alias is empty; all security properties of Kafka's client; `GET /{index}/_settings` shows the password and the private key; Kinesis: an index that starts at an empty shard, or with `latest`, pauses, and a shard may read another one after a split | the id comes from the message, so reading it again writes the same document; a failure of the node, such as a full disk, is waited out; `_state` answers for the indices that a wildcard or an alias names; certificates and keys as PEM, `PLAIN` and `SCRAM`, and other security properties are a 400; the password, the private key and the secret key of AWS are not shown; Kinesis: starts anywhere, and keeps to its shard (35.1.0) |
| Updates through ingest pipelines | a pipeline that moves the document of an `_update` is a 409, and one that drops it a 500 | a pipeline that moves or splits it is a 400, and one that drops it a `noop` (33.0.0) |
| Ingest pipelines | every processor, `script` and `if` | 45 processors with `script`, and `if` (35.1.0), `grok`, `dissect`, `user_agent` (with the built-in `regex_file` only) and `geoip` (with [databases you bring](../../guides/ingestion/#places-of-ip-addresses)) included, and `text_image_embedding` (38.1.0); a pipeline that sets `_version` or `_if_seq_no`; grok runs on `fancy-regex`, so rare Oniguruma syntax may match differently |

| `time_zone` in a query | `europe/helsinki` and `EST` are a 400 in `range`, and an unknown zone is a 500 in `query_string` | both names are read; an unknown zone is a 400 (7.3.0) |

| Remote-backed storage | replicas download from the repository; the log is uploaded every 650 ms (`translog.buffer_interval`); a node may join with other attributes in `mixed` mode | replicas copy from their primary and are not in `_remotestore/stats`; `_remotestore/metadata` has sequence numbers instead of generations, and no checksums (32.0.0); the log is uploaded at once, and writes that wait share the next upload; every node needs the same attributes; health is green while a restored shard downloads, and requests to it wait |

| Search replicas | `index.auto_expand_search_replicas`; a lost copy waits a minute before it starts elsewhere; copies move to a search node that joins | that setting is refused; a lost copy starts elsewhere at once; copies stay where they are (10.0.0) |

| Index tiers (`_tier`) | experimental, behind a flag; a warm copy stays in the repository, and its node reads parts of it through a cache; a move waits until every replica has a node of the tier; a node with `warm` is not hot | no flag; a warm copy is a whole one on the disk of its node; a move ends without the replicas that find no node; a node with `data` and `warm` is both (vNEXT) |

| Security requests that do nothing | 3.10 has dropped `GET`, `POST` and `PUT api/cache`, `api/migrate` and `api/validate` | answers as 2.19 did: a 501, and a 400 that says there is nothing to migrate (vNEXT) |

| Searchable snapshots | search the snapshot's own Lucene files; without a warm node the shards stay unassigned; the snapshots may be 5 times the size of the cache | the first restore of a snapshot makes its segments, kept beside it in the repository; without a warm node the restore is a 400; no limit relative to the cache |

| Failed logins in a cluster | each node counts and blocks a client address on its own | every node counts the failures of all nodes, so a blocked client is blocked everywhere (8.2.0, see [Failed logins](../../guides/authentication/#failed-logins)) |

| `do_not_fail_on_forbidden` | a permission on an alias also counts for its indices by their own names; `_cat/shards` shows every index | the alias only; the permitted indices (23.9.0, see [Leave out forbidden indices](../../guides/users-and-roles/#leave-out-forbidden-indices)) |
| `plugins.security.nodes_dn` | without it only certificates with a special object id (`plugins.security.cert.oid`) are nodes; a node that it leaves out starts and never joins | without it every certificate of `transport.tls.ca_file` is a node's, and there is no such object id; a node that it leaves out does not start and says why (33.1.0, see [Name the nodes](../../guides/clustering/#name-the-nodes)) |
| `plugins.security.dls.write_blocked` | refuses a write with a 500, and every item of a `_bulk` that goes to the same shard; a by-query request only when something matched | the same texts with a 403, each item by itself, by-query requests at once (39.1.0) |
| `plugins.security.compliance.immutable_indices` | a refused update or deletion in a `_bulk` takes the items of its shard with it | fails alone; index policies and `data.retention` leave [the index](../../guides/locked-indices/) alone too (39.1.0) |
| `plugins.security.protected_indices.*` | the 403 says `no permissions for []` | the 403 names the action (39.1.0) |
| `now` in a `dls` | refused unless `plugins.security.allow_now_in_dls` is on | works always |

| `api/allowlist` | an administrator with a certificate goes around the list; a request that does not exist is told so; a `replace` of a field that is `false` fails | whoever may change the list can always reach `api/allowlist`, and nothing else goes around it; any request that is not on it is a 403; `replace` works (25.10.0, see [Answer only some requests](../../guides/users-and-roles/#answer-only-some-requests)) |
| Changes through `api/securityconfig` | takes a configuration with which nobody can sign in | refuses it with a 400 that says why, as it does what it does not support; `**********` in a body keeps the secret in that place (25.10.0, see [Change it over the REST API](../../guides/single-sign-on/#change-it-over-the-rest-api)) |

| `api/securityconfig`, `api/cache/user/{name}` | shows the secrets of `config.yml` to every admin; forgets one user | shows `**********` for them; forgets every sign-in, so the others sign in again with their next request (23.9.0) |

| `_termvectors`, `_mtermvectors` | read stored term vectors if a field has them; 500 for another `version`; a `filter` that is no object never gets an answer | the text is split again; 409 for another `version`; a 400 for that `filter`; 403 for a user whose role hides documents or fields (14.5.0) |

| `_plugins/_ppl/_explain` | shows the plans of Calcite, its second engine; `format=yaml` and the modes `simple`, `cost` and `extended` show them in other forms | shows the operators that run, as OpenSearch does with `plugins.calcite.enabled: false`; the other forms are a 400 (25.6.0) |
| `_plugins/_sql/_explain` | a computed condition, order or group is a script in the search | an operator above the search (25.6.0) |

| SQL and PPL: `match(…) OR` a computed condition | a document that only the computed condition finds has the score 1 | the score 0, last in PPL (25.11.0) |

| PPL: [`earliest=`](../../guides/ppl/#search-for-words) with a time that cannot be read, `source=logs -error` | finds nothing, or leaves the sign out | a 400 (35.0.0) |

| PPL: `source=logs d=-1`, `user@example.com`, `"AND"`, and words on an alias | a 400 or a 500, or finds others | finds the documents (35.0.0) |

| PPL: `head 2 \| where match(…)` | searches first, then takes two rows | a 500: the function cannot be pushed down (25.11.0) |

| PPL: `eventstats … by` | the rows come in the order of a hash table | the rows keep their order (25.11.0) |

| PPL: `rex mode=sed` with `g` or `i` | writes `$1` where the expression has `\1` | writes what the group found (25.11.0) |

| PPL: `join`, `lookup` | the rows come in the order of the values they meet by; a join stops at 50,000 rows of the second index | the rows keep their order; every row is joined, or a 429 says that memory is short (25.11.0) |

| PPL: a pattern that does not compile, a trend of a text | a 500 | a 400 with the reason (25.11.0) |

| SQL and PPL: a statement that takes longer than `plugins.ppl.query.timeout` | mostly a 500, with one of several errors | always a 504, `Query execution timed out after 5m` (33.0.0) |
| SQL and PPL: an expression on a field with several values | a 400 or a 500 | takes the first value (26.0.0) |

| SQL and PPL: a date whose format has no time | the type `date`, `2024-01-01` | the type `timestamp`, `2024-01-01 00:00:00` |

| Settings of notifications | `host_deny_list` replaces that of `opensearch.yml`; a name in it is looked up | it comes on top of that of the configuration; a name is compared with that in the URL (28.2.0) |

| PPL: `plugins.ppl.subsearch.maxout` | 10,000: `in [source=…]` leaves further rows out without a word | 0, which looks among all (28.1.0) |

| PPL: [`v = [source=…]`](../../guides/ppl/#ask-another-index-in-a-condition) and `in` with an `integer` and a `long` | finds nothing | compares the numbers (28.1.0) |

| PPL: `plugins.ppl.join.subsearch_maxout` | 50,000: a join leaves further rows out without a word | 0, which reads all; more than the memory holds is a 429 (28.0.0) |

| SQL: a window function beside `ORDER BY` or `LIMIT` | both come first and change its numbers: `COUNT(*) OVER () … LIMIT 2` is 2 | both come last: it is the number of all rows (26.1.0) |

| PPL: `streamstats` with `window` and `by` | a 500 beside object fields, and with `dc` | the aggregates of the window (26.0.0) |

| PPL: `timechart timefield=n` of a number | steps of 60,000 | a 400 (26.0.0) |

| PPL: `filter(l, x -> x > 1 and x < 5)` and other conditions of several parts, or that read a field or `null` | a 500 | the values that meet it (26.0.0) |

| PPL: JSON functions of a text that is no JSON | a 500 from `json_set`, `json_delete`, `json_append`, `json_extend`, `json_keys` | `null` (26.0.0) |

| PPL: `json_append` to an object | adds a field `meaningless_key` | leaves the object as it is (26.0.0) |

| PPL: [a metric](../../guides/prometheus-in-ppl/) with `!=`, `or`, `like` or a condition on `@value` | a 500 | asks the rows that came; a 400 before a `stats` (39.0.0) |

| [PromQL through `_directquery`](../../guides/prometheus-in-ppl/#ask-in-promql) that Prometheus refuses | a 200 without results | a 200 with the reason in `error` (39.0.0) |

| Data sources | `prometheus`, `s3glue` and `security_lake`; need a master key in `opensearch.yml` | `prometheus`, without a master key (39.0.0) |

| Workload groups | need a plugin that the default distribution lacks; `memory` is a share of the Java heap; `total_completions` counts one for each shard; a body without a name or limits is a 500 | [built in](../../guides/sharing-a-node/); a share of the node's memory; one for each node's part of a search; a 400 (25.8.0) |
| [Search backpressure](../../guides/sharing-a-node/#stop-searches-when-the-node-is-busy) | charges a whole search with what the node that was asked does itself; stops searches in no order; settings for native memory, and `interval_millis` in its file | charges it with what its parts on that node used; the longest one goes first; refuses those settings, and looks every second (28.3.0) |
| [Admission control](../../guides/sharing-a-node/#refuse-new-work-when-the-node-is-busy) | counts each shard and phase of a search; starts two minutes after the node; limits for cluster administration and native memory | counts a search once for each node; starts once 30 seconds are measured, for the disk 2 minutes; refuses those settings (28.4.0) |

| Rules of workload groups | hold after up to 5 seconds; without the security plugin `principal` is refused, and with it turned off no rule holds | hold at once; without security, a rule with `principal` fits no search and the others work (25.8.0) |
| Query insights | keeps the top searches of each day in an index unless told not to, also in a repository; one entry per shard in `task_resource_usages`; 1,000 finished searches | keeps the last two windows in memory, and an index for each day [when asked](../../guides/slow-searches/#look-at-last-night) (30.0.0); one entry per node; the time of a search is not split into phases (25.8.0); 50 finished searches for each node (25.13.0) |
| Tasks | a search has a task for each shard, and a `_msearch` and each scroll page one of their own | a search has a task for each node, and so has each search of a `_msearch` (25.13.0) |
| [Flow Framework](../../guides/set-up-in-one-go/) | steps that do not wait for each other run at once; parameters of a request that waits are lost; `PUT …?provision=true` only changes the template; `noop` may sleep past its `node_timeout` | steps run one after another; parameters always count; `PUT …?provision=true` sets things up; `node_timeout` holds for every step; a workflow cannot be deprovisioned while it is being carried out (25.12.0) |
| `explain` on a `hybrid` | changes the scores of the hits a little: they are made comparable twice | leaves them as they are, so the parts of an explanation add up to the score (37.3.0) |
