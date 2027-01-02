#!/usr/bin/env node
// Turns `edgewit-bench compare` results (bench/compare/results/*.md) into src/generated/benchmark.json, which the release
// post and the benchmarks page render. Run it after a new results file lands:
//
//   node scripts/bench-to-json.mjs                       # the "latest" and "baseline" files named in docs/benchmarks.md
//   node scripts/bench-to-json.mjs <latest.md> [<baseline.md>]
//
// Paths are relative to the repository root. Tables are read by their column names, so the script keeps working when
// a results file adds or reorders columns.

import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const siteDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const repoDir = resolve(siteDir, '..');
const out = join(siteDir, 'src/generated/benchmark.json');

/** The file a markdown link right after `label` points to, in docs/benchmarks.md. */
function linkedFrom(label) {
	const text = readFileSync(join(repoDir, 'docs/benchmarks.md'), 'utf8');
	const match = text.match(new RegExp(`${label}[^\\[]*\\[[^\\]]*\\]\\(([^)]+\\.md)\\)`));
	if (!match) throw new Error(`docs/benchmarks.md names no "${label}" results file`);
	return relative(repoDir, resolve(repoDir, 'docs', match[1]));
}

/** Every markdown table under a `## heading` that starts with `heading`, as arrays of row objects. */
function tablesUnder(markdown, heading) {
	const lines = markdown.split('\n');
	const start = lines.findIndex((line) => line.startsWith(`## ${heading}`));
	if (start < 0) return [];
	const tables = [];
	let current = null;
	for (const line of lines.slice(start + 1)) {
		if (line.startsWith('## ')) break;
		if (!line.startsWith('|')) {
			current = null;
			continue;
		}
		const cells = line.slice(1, -1).split('|').map((cell) => cell.trim());
		if (cells.every((cell) => /^:?-+:?$/.test(cell))) continue;
		if (!current) {
			current = { columns: cells, rows: [] };
			tables.push(current);
		} else {
			current.rows.push(Object.fromEntries(current.columns.map((column, i) => [column, cells[i]])));
		}
	}
	return tables.map((table) => table.rows);
}

/** A table cell as a number; null when the cell is missing or holds no number (such as "–"). */
function number(value) {
	const digits = value === undefined ? '' : String(value).replace(/[^0-9.]/g, '');
	return digits === '' ? null : Number(digits);
}

/** Whether Edgewit and OpenSearch gave the same total: the cell is "yes", or names each server's own. */
function agrees(cell) {
	if (cell === undefined) return null;
	const total = (server) => cell.match(new RegExp(`${server}: ([^,]+)`))?.[1];
	return cell === 'yes' || (total('edgewit') !== undefined && total('edgewit') === total('opensearch'));
}

/** OpenSearch's p50 of each search in each round, from the "Each round" section, when the run had several. */
function roundsOf(markdown) {
	const rows = tablesUnder(markdown, 'Each round').find((table) => table[0]?.search !== undefined) ?? [];
	return Object.fromEntries(rows.map((row) => [row.search, row.opensearch.split('/').map(number)]));
}

function parse(path) {
	const markdown = readFileSync(join(repoDir, path), 'utf8');
	const title = markdown.match(/^# (.+)$/m)?.[1] ?? path;
	const date = path.match(/(\d{4}-\d{2}-\d{2})/)?.[1] ?? null;
	// Edgewit's version, when the file names it ("Edgewit 2.0.0-alpha.34", "Edgewit at c6c57fa (2.0.0-alpha.37)").
	const version =
		markdown.match(/Edgewit (?:at \w+ \()?(\d+\.\d+\.\d+(?:-[a-z]+\.\d+)?)/)?.[1] ?? null;
	const rounds = roundsOf(markdown);
	const searches = (tablesUnder(markdown, 'Search latency')[0] ?? []).map((row) => ({
		search: row.search,
		edgewit_p50: number(row['edgewit p50']),
		edgewit_p90: number(row['edgewit p90']),
		opensearch_p50: number(row['opensearch p50']),
		opensearch_p90: number(row['opensearch p90']),
		elasticsearch_p50: number(row['elasticsearch p50']),
		elasticsearch_p90: number(row['elasticsearch p90']),
		quickwit_p50: number(row['quickwit p50']),
		quickwit_p90: number(row['quickwit p90']),
		totals_agree: row['hits.total agree'] === undefined ? null : row['hits.total agree'] === 'yes',
		opensearch_total_agrees: agrees(row['hits.total agree']),
		opensearch_rounds: rounds[row.search] ?? [],
	}));
	const load = (tablesUnder(markdown, 'Mixed load')[0] ?? []).map((row) => ({
		clients: number(row.clients),
		server: row.server,
		requests_per_s: number(row['requests/s']),
		p50_ms: number(row['p50 ms']),
		p99_ms: number(row['p99 ms']),
		errors: number(row.errors),
	}));
	const ingest = (tablesUnder(markdown, 'Ingest and resources')[0] ?? []).map((row) => ({
		server: row.server,
		docs: number(row.docs),
		ingest_s: number(row['ingest s']),
		docs_per_s: number(row['docs/s']),
		rss_idle_mib: number(row['RSS idle MiB']),
		rss_after_ingest_mib: number(row['RSS after ingest MiB']),
		rss_after_searches_mib: number(row['RSS after searches MiB']),
		disk_mib: number(row['disk MiB']),
		start_s: number(row['start s']),
	}));
	if (searches.length === 0) throw new Error(`${path} has no "Search latency" table`);
	return { source: path, title, date, version, searches, load, ingest };
}

const [latestArg, baselineArg] = process.argv.slice(2);
const latest = parse(latestArg ?? linkedFrom('The latest is'));
const sensors = parse(linkedFrom('The latest with sensor readings is'));
const baseline = parse(baselineArg ?? linkedFrom('\\*\\*Baseline:\\*\\*'));
// Memory and disk come from the newest run that measured them. Ingest speed needs a run that loaded the corpus:
// later rounds search the indices already loaded (`--skip-ingest`) and report no docs/s.
const memoryFrom = latest.ingest.length > 0 ? latest : baseline;
const loaded = (run) => run.ingest.some((row) => row.docs_per_s);
const ingestFrom = loaded(latest) ? latest : baseline;
const pick = (run) => ({ source: run.source, version: run.version, rows: run.ingest });

const data = {
	generated_by: 'site/scripts/bench-to-json.mjs',
	latest,
	sensors,
	baseline,
	memory: pick(memoryFrom),
	ingest: pick(ingestFrom),
};
writeFileSync(out, `${JSON.stringify(data, null, '\t')}\n`);
console.log(`wrote ${relative(repoDir, out)} from ${latest.source} (baseline ${baseline.source})`);
