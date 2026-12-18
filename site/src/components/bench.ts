// Benchmark numbers for the release post and the benchmarks page. They come from src/generated/benchmark.json, which
// scripts/bench-to-json.mjs generates from bench/compare/results: never edit numbers in a page by hand.
import data from '../generated/benchmark.json';

export type Search = (typeof data.latest.searches)[number];

export const repository = 'https://github.com/viljami/edgewit';
export const sourceUrl = (path: string) => `${repository}/blob/main/${path}`;

export const latest = data.latest;
export const baseline = data.baseline;
export const ingest = data.ingest;
export const memory = data.memory;

/** What each benchmark search does, for readers who do not know http_logs. */
export const SEARCH_KIND: Record<string, string> = {
	'match-all': 'match_all',
	term: 'term on a keyword',
	'multi-term-filter': 'term + filter',
	range: 'one-day date range',
	'200s-in-range': 'date range + status 200',
	'400s-in-range': 'date range + status 400',
	'hourly-agg': 'hourly date_histogram',
	'hourly-agg-with-filter-and-metrics': 'filtered date_histogram + min/max/avg',
	'status-terms-agg': 'terms aggregation',
	'desc-sort-size': 'sort by size, descending',
	'asc-sort-size': 'sort by size, ascending',
	'range-size': 'numeric range',
	'desc-sort-timestamp': 'sort by time, newest first',
	'asc-sort-timestamp': 'sort by time, oldest first',
	'match-request': 'full-text match, one word',
	'match-request-and': 'full-text match, three words, AND',
	'match-phrase-request': 'match_phrase',
	'multi-match-request': 'multi_match over two fields',
	'prefix-request': 'prefix',
	'wildcard-request-raw': 'leading wildcard on a keyword',
	'match-with-sort': 'full-text match sorted by time',
};

/** Searches grouped as the release post discusses them. */
export const GROUPS: { name: string; searches: string[] }[] = [
	{
		name: 'Aggregations',
		searches: ['hourly-agg', 'hourly-agg-with-filter-and-metrics', 'status-terms-agg'],
	},
	{
		name: 'Sorting',
		searches: ['desc-sort-timestamp', 'asc-sort-timestamp', 'desc-sort-size', 'asc-sort-size', 'match-with-sort'],
	},
	{
		name: 'Filters and ranges',
		searches: ['match-all', 'term', 'multi-term-filter', 'range', '200s-in-range', '400s-in-range', 'range-size'],
	},
	{
		name: 'Full text',
		searches: [
			'match-request',
			'match-request-and',
			'match-phrase-request',
			'multi-match-request',
			'prefix-request',
			'wildcard-request-raw',
		],
	},
];

/** How many times faster Edgewit is than OpenSearch at p50: above 1 Edgewit wins, below 1 OpenSearch does. */
export const speedup = (s: Search) => s.opensearch_p50 / s.edgewit_p50;

const geomean = (values: number[]) => Math.exp(values.reduce((sum, v) => sum + Math.log(v), 0) / values.length);

/** "3.1× faster" / "1.8× slower" / "about even", from the Edgewit side. */
export function versus(ratio: number) {
	if (ratio >= 1.1) return `${ratio.toFixed(1)}× faster`;
	if (ratio <= 1 / 1.1) return `${(1 / ratio).toFixed(1)}× slower`;
	return 'about even';
}

export const ms = (value: number | null) =>
	value === null ? 'n/a' : (value >= 100 ? value.toFixed(0) : value >= 10 ? value.toFixed(1) : value.toFixed(2));

function find(run: typeof latest | typeof baseline, name: string) {
	return run.searches.find((s) => s.search === name);
}

/** A group's searches with their ratio against OpenSearch now and in the baseline run, each within its own run. */
export function groupRows(group: (typeof GROUPS)[number]) {
	return group.searches
		.map((name) => {
			const now = find(latest, name);
			const before = find(baseline, name);
			return now && { ...now, ratio: speedup(now), baselineRatio: before ? speedup(before) : null };
		})
		.filter((row) => row !== undefined);
}

const ratios = latest.searches.map(speedup);
const load = (clients: number, server: string) =>
	latest.load.find((row) => row.clients === clients && row.server === server);
const maxClients = Math.max(...latest.load.map((row) => row.clients));
const ingestRow = (server: string) => ingest.rows.find((row) => row.server === server);
const memoryRow = (server: string) => memory.rows.find((row) => row.server === server);

/** The aggregate numbers the release post quotes. */
export const summary = {
	searches: latest.searches.length,
	edgewitFaster: ratios.filter((r) => r >= 1.1).length,
	aboutEven: ratios.filter((r) => r < 1.1 && r > 1 / 1.1).length,
	opensearchFaster: ratios.filter((r) => r <= 1 / 1.1).length,
	/** Geometric mean of the per-search ratios: the fair average of "times faster". */
	geomeanVsOpenSearch: geomean(ratios),
	/** The same for the baseline run, before any optimization. */
	geomeanBaselineVsOpenSearch: geomean(baseline.searches.map(speedup)),
	allTotalsAgree: latest.searches.every((s) => s.totals_agree !== false),
	maxClients,
	edgewitRps: load(maxClients, 'edgewit')?.requests_per_s ?? null,
	opensearchRps: load(maxClients, 'opensearch')?.requests_per_s ?? null,
	quickwitRps: load(maxClients, 'quickwit')?.requests_per_s ?? null,
	edgewitP99: load(maxClients, 'edgewit')?.p99_ms ?? null,
	opensearchP99: load(maxClients, 'opensearch')?.p99_ms ?? null,
	/** Client counts at which Edgewit served more requests per second than OpenSearch. */
	edgewitAheadAt: [...new Set(latest.load.map((row) => row.clients))].filter(
		(n) => (load(n, 'edgewit')?.requests_per_s ?? 0) > (load(n, 'opensearch')?.requests_per_s ?? 0),
	),
	loadClients: [...new Set(latest.load.map((row) => row.clients))],
	edgewitRss: memoryRow('edgewit')?.rss_after_searches_mib ?? null,
	opensearchRss: memoryRow('opensearch')?.rss_after_searches_mib ?? null,
	quickwitRss: memoryRow('quickwit')?.rss_after_searches_mib ?? null,
	edgewitDisk: memoryRow('edgewit')?.disk_mib ?? null,
	opensearchDisk: memoryRow('opensearch')?.disk_mib ?? null,
	quickwitDisk: memoryRow('quickwit')?.disk_mib ?? null,
	edgewitDocsPerS: ingestRow('edgewit')?.docs_per_s ?? null,
	opensearchDocsPerS: ingestRow('opensearch')?.docs_per_s ?? null,
	quickwitDocsPerS: ingestRow('quickwit')?.docs_per_s ?? null,
	docs: memoryRow('edgewit')?.docs ?? null,
};

/** A ratio as the words a reader expects: "1.3× slower", "2.0× faster". */
export const times = (ratio: number) => (ratio >= 1 ? `${ratio.toFixed(1)}× faster` : `${(1 / ratio).toFixed(1)}× slower`);

export const fmt = (value: number | null, digits = 1) => (value === null ? 'n/a' : value.toFixed(digits));
export const int = (value: number | null) => (value === null ? 'n/a' : Math.round(value).toLocaleString('en-US'));
