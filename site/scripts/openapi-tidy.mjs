#!/usr/bin/env node
// Prepares the server's OpenAPI document (openapi/edgewit.json, written by scripts/openapi.sh) for the API reference
// pages, and writes openapi/edgewit.site.json. Nothing is added that the server does not serve: this groups the
// operations by tag, gives each a unique operationId (the server's are the Rust handler names, such as "get"), and
// turns the Rust doc comments into short summaries. Runs before every `dev` and `build`.

import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const siteDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const source = join(siteDir, 'openapi/edgewit.json');
const target = join(siteDir, 'openapi/edgewit.site.json');

const OPENSEARCH_DOCS = 'https://docs.opensearch.org/latest/api-reference';
// The reference OpenSearch version (spec §1): the one CI's oracle runs and `GET /` reports.
const OPENSEARCH_VERSION = readFileSync(join(siteDir, '../.github/workflows/ci.yml'), 'utf8').match(
	/OPENSEARCH_VERSION:\s*"([^"]+)"/,
)[1];

/** Tags, in the order the sidebar shows them; the first whose test matches a path wins. */
const TAGS = [
	{
		name: 'Cluster',
		description: 'Server info and health. Clients probe `GET /` to detect the OpenSearch version.',
		docs: `${OPENSEARCH_DOCS}/cluster-api/cluster-health/`,
		test: (path) => path === '/' || path.startsWith('/_cluster'),
	},
	{
		name: 'Edgewit',
		description: 'Edgewit-only endpoints under `/_edgewit/`, which can never collide with an index name.',
		test: (path) => path.startsWith('/_edgewit'),
	},
	{
		name: 'Machine learning',
		description: 'Connectors, models, agents and their memory, under `/_plugins/_ml/`.',
		test: (path) => /^\/(_plugins\/_ml)(\/|$)/.test(path),
	},
	{
		name: 'Search quality',
		description: 'Search experiments, learning to rank and user behavior insights.',
		test: (path) => /^\/(_plugins\/_search_relevance|_plugins\/ubi|_plugins\/_ltr|_ltr)(\/|$)/.test(path),
	},
	{
		name: 'Alerting',
		description: 'Monitors, anomaly detectors and the channels that messages go to.',
		test: (path) => /^\/(_plugins\/_alerting|_plugins\/_anomaly_detection|_plugins\/_notifications)(\/|$)/.test(path),
	},
	{
		name: 'Index management',
		description: 'Lifecycle policies, rollups, transforms, snapshot policies and replication from another cluster.',
		test: (path) => /^\/(_plugins\/_ism|_plugins\/_rollup|_plugins\/_transform|_plugins\/_sm|_plugins\/_replication)(\/|$)/.test(path),
	},
	{
		name: 'SQL and PPL',
		description: 'Queries in SQL and in the Piped Processing Language.',
		test: (path) => /^\/(_plugins\/_sql|_plugins\/_ppl)(\/|$)/.test(path),
	},
	{
		name: 'Snapshots',
		description: 'Repositories, snapshots, and shards in object storage.',
		test: (path) => /^\/(_snapshot|_remotestore)(\/|$)/.test(path),
	},
	{
		name: 'Ingest',
		description: 'Ingest pipelines, and metrics from OpenTelemetry and Prometheus.',
		test: (path) => /^\/_ingest\/|\/(_otlp|_prometheus)\//.test(path),
	},
	{
		name: 'Nodes and _cat',
		description: 'Nodes, tasks, and the tables of `_cat`.',
		test: (path) => /^\/(_cat|_nodes|_tasks)(\/|$)/.test(path),
	},
	{
		name: 'Bulk',
		description: 'NDJSON `index`, `create`, `update` and `delete` actions, streamed with backpressure.',
		docs: `${OPENSEARCH_DOCS}/document-apis/bulk/`,
		test: (path) => path.endsWith('/_bulk'),
	},
	{
		name: 'Search',
		description: 'Structured and full-text queries, sorting, paging and aggregations.',
		docs: `${OPENSEARCH_DOCS}/search-apis/search/`,
		test: (path) =>
			/\/(_search|_count|_msearch|_search_shards|_field_caps|_rank_eval|_render|_validate|_explain|_knn|_asynchronous_search)(\/|$)/.test(path),
	},
	{
		name: 'Documents',
		description: 'Index, create, get, update and delete documents, one by one or by a query.',
		docs: `${OPENSEARCH_DOCS}/document-apis/index/`,
		test: (path) =>
			/\/_(doc|create|update|source|mget|reindex|delete_by_query|update_by_query|m?termvectors)(\/|$)/.test(path),
	},
	{
		name: 'Indices',
		description: 'Indices, their mappings, settings, aliases and templates; data streams; synonyms; refresh.',
		docs: `${OPENSEARCH_DOCS}/index-apis/index/`,
		test: () => true,
	},
];

/** Short summaries, by `METHOD path`. Anything missing falls back to the server's own summary. */
const SUMMARIES = {
	'GET /': 'Server info',
	'HEAD /': 'Check the server answers',
	'GET /_cluster/health': 'Cluster health',
	'GET /_edgewit/openapi.json': 'This OpenAPI document',
	'GET /_edgewit/docs': 'Interactive API reference',
	'POST /_bulk': 'Bulk operations',
	'PUT /_bulk': 'Bulk operations (PUT)',
	'POST /{index}/_bulk': 'Bulk operations on one index',
	'PUT /{index}/_bulk': 'Bulk operations on one index (PUT)',
	'GET /_cat/indices': 'List indices',
	'GET /_cat/indices/{index}': 'List matching indices',
	'GET /_refresh': 'Refresh every index (GET)',
	'POST /_refresh': 'Refresh every index',
	'GET /{index}/_refresh': 'Refresh indices (GET)',
	'POST /{index}/_refresh': 'Refresh indices',
	'PUT /{index}': 'Create an index',
	'GET /{index}': 'Get indices',
	'HEAD /{index}': 'Check an index exists',
	'DELETE /{index}': 'Delete indices',
	'GET /{index}/_mapping': 'Get mappings',
	'PUT /{index}/_mapping': 'Add fields to a mapping',
	'GET /{index}/_search': 'Search (GET)',
	'POST /{index}/_search': 'Search',
	'GET /{index}/_count': 'Count (GET)',
	'POST /{index}/_count': 'Count',
	'POST /{index}/_doc': 'Index a document with a generated id',
	'PUT /{index}/_doc/{id}': 'Index a document',
	'POST /{index}/_doc/{id}': 'Index a document (POST)',
	'GET /{index}/_doc/{id}': 'Get a document',
	'HEAD /{index}/_doc/{id}': 'Check a document exists',
	'DELETE /{index}/_doc/{id}': 'Delete a document',
	'PUT /{index}/_create/{id}': 'Create a document',
	'POST /{index}/_create/{id}': 'Create a document (POST)',
	'POST /{index}/_update/{id}': 'Partially update a document',
};

const METHODS = ['get', 'put', 'post', 'delete', 'head', 'patch', 'options'];

/** `POST /{index}/_doc/{id}` → `post-index-doc-id`. */
const operationId = (method, path) =>
	[method, ...path.split('/').map((part) => part.replace(/[{}_]/g, ''))].filter(Boolean).join('-').replace(/\.json$/, '') ||
	method;

/** Rust intra-doc links (`[`all`]`) have no target outside rustdoc: keep their text. */
// Sentences about the HTTP framework are implementation notes, not API behavior.
const rustdoc = (text) => text.replace(/\[(`[^`]+`)\](?!\()/g, '$1').replace(/(^|\. )axum [^.]*\./g, '$1').trim();

/** The server's doc comments start with "Handles `…`" and use a Rust "# Errors" heading. */
function tidy(operation, method, path) {
	const key = `${method.toUpperCase()} ${path}`;
	const fromServer = rustdoc(operation.summary ?? '')
		.replace(/^Handles `[^`]+`(?: and `[^`]+`)?[.,:;]?\s*/, '')
		.replace(/\.$/, '');
	const description = [fromServer && SUMMARIES[key] ? `${fromServer[0].toUpperCase()}${fromServer.slice(1)}.` : null]
		.concat(rustdoc(operation.description ?? '').replace(/^# Errors\s*/m, '**Errors:** '))
		.filter(Boolean)
		.join('\n\n');
	return {
		...operation,
		operationId: operationId(method, path),
		summary: SUMMARIES[key] ?? (fromServer || key),
		description,
		tags: [TAGS.find((tag) => tag.test(path)).name],
	};
}

const document = JSON.parse(readFileSync(source, 'utf8'));
for (const [path, item] of Object.entries(document.paths)) {
	for (const method of METHODS) {
		if (item[method]) item[method] = tidy(item[method], method, path);
	}
}
document.tags = TAGS.map(({ name, description, docs }) => ({
	name,
	description,
	...(docs ? { externalDocs: { description: 'OpenSearch documentation', url: docs } } : {}),
}));
document.info.description = [
	document.info.description,
	`Every endpoint follows the OpenSearch documentation of the version \`GET /\` reports (${OPENSEARCH_VERSION}). ` +
		'This reference is generated from the routes the server registers, so it lists only endpoints that exist. ' +
		'Those of the security plugin, `/_plugins/_security/…`, are in the guide to users and roles. ' +
		'A running server serves the same document at `/_edgewit/openapi.json` and an interactive page at `/_edgewit/docs`.',
].join('\n\n');
document.servers = [{ url: 'http://localhost:9200', description: 'A local Edgewit' }];

writeFileSync(target, `${JSON.stringify(document, null, 2)}\n`);
console.log(`wrote ${target}`);
