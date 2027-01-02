// Benchmark numbers for the release post and the benchmarks page. They come from src/generated/benchmark.json, which
// scripts/bench-to-json.mjs generates from bench/compare/results: never edit numbers in a page by hand.
import data from '../generated/benchmark.json';

export type Search = (typeof data.latest.searches)[number];

export const repository = 'https://github.com/viljami/edgewit';
export const sourceUrl = (path: string) => `${repository}/blob/main/${path}`;

export const latest = data.latest;
/** The run with sensor readings in place of log lines. */
export const sensors = data.sensors;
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
	'sensors-last-hour': 'each sensor by the minute',
	'sensors-last-day': 'each sensor by 15 minutes',
	'sensors-last-week': 'each sensor by the hour',
	'sensors-last-month': 'each sensor by 6 hours',
	'one-sensor-last-day': 'one sensor by 15 minutes',
	'rooms-last-day': 'average of each room',
	'latest-readings': 'the 20 latest readings',
	'warm-readings': 'numeric range sorted by time',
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

/** The searches of the sensor readings. */
export const SENSOR_GROUPS: typeof GROUPS = [
	{
		name: 'Average, lowest and highest over time',
		searches: [
			'sensors-last-hour',
			'sensors-last-day',
			'sensors-last-week',
			'sensors-last-month',
			'one-sensor-last-day',
		],
	},
	{ name: 'Others', searches: ['rooms-last-day', 'latest-readings', 'warm-readings'] },
];

/** How many times faster Edgewit is than OpenSearch at p50: above 1 Edgewit wins, below 1 OpenSearch does. */
export const speedup = (s: Search) => s.opensearch_p50 / s.edgewit_p50;

/** How many times faster Edgewit is than another server at p50, for the searches the other has a time for. */
const speedupsOver = (server: 'elasticsearch' | 'quickwit') =>
	latest.searches
		.map((s) => ({ edgewit: s.edgewit_p50, other: s[`${server}_p50`] }))
		.flatMap(({ edgewit, other }) => (other === null ? [] : [other / edgewit]));

/** Searches whose OpenSearch time changed more than threefold between the rounds, with its fastest and slowest one. */
export const unsteady = latest.searches
	.filter((s) => s.opensearch_rounds.length > 1)
	.map((s) => ({ search: s.search, min: Math.min(...s.opensearch_rounds), max: Math.max(...s.opensearch_rounds) }))
	.filter(({ min, max }) => max > 3 * min);

const geomean = (values: number[]) => Math.exp(values.reduce((sum, v) => sum + Math.log(v), 0) / values.length);

/** "3.1× faster" / "1.8× slower" / "about even", from the Edgewit side. */
export function versus(ratio: number) {
	if (ratio >= 1.1) return `${ratio.toFixed(1)}× faster`;
	if (ratio <= 1 / 1.1) return `${(1 / ratio).toFixed(1)}× slower`;
	return 'about even';
}

export const ms = (value: number | null) =>
	value === null ? 'n/a' : (value >= 100 ? value.toFixed(0) : value >= 10 ? value.toFixed(1) : value.toFixed(2));

/** A group's searches in a run, the latest unless told otherwise, each with its ratio against OpenSearch. */
export function groupRows(group: (typeof GROUPS)[number], run: { searches: Search[] } = latest) {
	return group.searches
		.map((name) => run.searches.find((s) => s.search === name))
		.filter((s) => s !== undefined)
		.map((s) => ({ ...s, ratio: speedup(s) }));
}

/** How many ratios count as faster, about even (within 10%) and slower. */
function tally(values: number[]) {
	const faster = values.filter((r) => r >= 1.1).length;
	const slower = values.filter((r) => r <= 1 / 1.1).length;
	return { faster, slower, even: values.length - faster - slower };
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
	edgewitFaster: tally(ratios).faster,
	aboutEven: tally(ratios).even,
	opensearchFaster: tally(ratios).slower,
	/** Geometric mean of the per-search ratios: the fair average of "times faster". */
	geomeanVsOpenSearch: geomean(ratios),
	/** Faster, about even and slower than Quickwit. */
	quickwit: tally(speedupsOver('quickwit')),
	/** The same against Elasticsearch. */
	elasticsearch: tally(speedupsOver('elasticsearch')),
	openSearchTotalsAgree: latest.searches.every((s) => s.opensearch_total_agrees !== false),
	/** Searches for which only Quickwit's total differs. */
	quickwitTotalsDiffer: latest.searches.filter((s) => s.totals_agree === false && s.opensearch_total_agrees).length,
	errors: latest.load.reduce((sum, row) => sum + (row.errors ?? 0), 0),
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

/** "29 December 2026" for "2026-12-29". */
export const longDate = (iso: string | null) =>
	iso === null
		? 'n/a'
		: new Date(iso).toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' });
