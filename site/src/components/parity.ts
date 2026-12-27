// How much of OpenSearch's REST API Edgewit answers, from the numbers scripts/parity.mjs measures before every build.
import parity from '../generated/parity.json';

/** The areas of the specification, as the page calls them. */
const NAMES: Record<string, string> = {
	asynchronous_search: 'Asynchronous search',
	block_cache: 'Block cache',
	cat: '`_cat`',
	cluster: 'Cluster',
	core: 'Documents, search and scripts',
	dangling_indices: 'Dangling indices',
	file_cache: 'File cache',
	flow_framework: 'Flow Framework',
	geospatial: 'Geospatial (GeoJSON uploads and `ip2geo`)',
	indices: 'Indices, aliases and templates',
	ingest: 'Ingest pipelines',
	ingestion: 'Ingestion from streams',
	insights: 'Query insights',
	ism: 'Index State Management',
	knn: 'k-NN (models, statistics and warm-up)',
	list: '`_list`',
	ltr: 'Learning to rank',
	ml: 'ML Commons',
	neural: 'Neural search statistics',
	nodes: 'Nodes',
	notifications: 'Notifications',
	observability: 'Observability',
	ppl: 'PPL',
	query: 'Data sources of SQL and PPL',
	remote_store: 'Remote-backed storage',
	replication: 'Cross-cluster replication',
	rollups: 'Rollups',
	rules: 'Rules',
	search_pipeline: 'Search pipelines',
	search_relevance: 'Search experiments',
	security: 'Security',
	security_analytics: 'Security analytics',
	sm: 'Snapshot management',
	snapshot: 'Snapshots',
	sql: 'SQL',
	tasks: 'Tasks',
	transforms: 'Transforms',
	ubi: 'User behavior insights',
	wlm: 'Workload management',
};

/** Rounded down, so that 100% means every request. */
const percent = (served: number, total: number) => Math.floor((100 * served) / total);

export const { opensearch, spec, served, total } = parity;
export const overall = percent(served, total);

/** The areas, those nearest to complete first. */
export const areas = parity.areas
	.map((area) => ({ ...area, name: NAMES[area.area] ?? area.area, percent: percent(area.served, area.total) }))
	.sort((a, b) => b.percent - a.percent || b.total - a.total);

export const specUrl = `https://github.com/opensearch-project/opensearch-api-specification/tree/${spec.commit}`;
