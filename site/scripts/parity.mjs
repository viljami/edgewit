#!/usr/bin/env node
// Measures how much of OpenSearch's REST API Edgewit answers, and writes src/generated/parity.json, which the home
// page, the compatibility page and the README's badge show. Starts the server and sends it every request of
// OpenSearch's official specification (openapi/opensearch-operations.json, see opensearch-operations.py). A request
// counts when a handler of its own answers, if only to say that the body is missing: the compatibility tests check
// what the answers say. `npm run openapi` runs this, so CI measures before every build of the site.

import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const siteDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const { opensearch, spec, areas } = JSON.parse(readFileSync(join(siteDir, 'openapi/opensearch-operations.json'), 'utf8'));
const target = join(siteDir, 'src/generated/parity.json');
const server = process.env.SERVER_BIN || join(siteDir, '../target/debug/edgewit');
const port = process.env.PARITY_PORT || '19298';

/** What stands in for a `{name}` in a path; any other gets a name that nothing has. */
const PARAMETERS = { metric: '_all', node_id: '_local' };

/**
 * Requests that get an answer without being served: a route with a name in its path takes them, or they are always
 * refused. They count only with an answer that shows they work.
 */
const PROOFS = [
	{ request: /^GET \/_nodes.*\/usage/, answer: /"rest_actions"/ },
	{ request: /^GET \/_nodes.*\/hot_threads$/, answer: /^::: / },
	{ request: /^POST \/_scripts\/painless\/_execute$/, body: { script: { source: '1 + 1' } }, answer: /"result"/ },
	{ request: /^GET \/_plugins\/_security\/api\/allowlist$/, answer: /"requests"/ },
	{ request: /^PUT \/_plugins\/_security\/api\/allowlist$/, body: { enabled: false }, answer: /"status":"OK"/ },
	{
		request: /^PATCH \/_plugins\/_security\/api\/allowlist$/,
		body: [{ op: 'add', path: '/config/requests/~1_cat~1nodes', value: ['GET'] }],
		answer: /"status":"OK"/,
	},
	{ request: / \/_plugins\/_security\/api\/tenancy\/config$/, body: { preferred_tenants: ['a'] }, answer: /"preferred_tenants"/ },
	{
		request: /^PUT \/_plugins\/_security\/api\/securityconfig/,
		body: { dynamic: { authc: { internal: { http_authenticator: { type: 'basic' } } } } },
		answer: /"status":"OK"/,
	},
	{
		request: /^PATCH \/_plugins\/_security\/api\/securityconfig/,
		body: [{ op: 'replace', path: '/config/dynamic/do_not_fail_on_forbidden', value: true }],
		answer: /"status":"OK"/,
	},
];

/** An API's path that was read as the name of an index. */
const READ_AS_INDEX = /no such index \[(_|favicon\.ico)/;

/** Whether a handler of its own answered `request`. */
function served(request, status, text, proof) {
	if (proof) return proof.answer.test(text);
	if (status === 405 || text.includes('no handler found for uri')) return false;
	// The answer to a HEAD has no body: Edgewit's to an unknown one is a bare 400.
	if (request.startsWith('HEAD ') && status === 400) return false;
	return !READ_AS_INDEX.test(text);
}

async function ask(password, request) {
	const [method, path] = request.split(' ');
	const proof = PROOFS.find((known) => known.request.test(request));
	const headers = { authorization: `Basic ${Buffer.from(`admin:${password}`).toString('base64')}` };
	if (proof?.body && method !== 'GET') headers['content-type'] = 'application/json';
	const url = path.replace(/\{(\w+)\}/g, (_, name) => PARAMETERS[name] ?? `parity-${name}`);
	const response = await fetch(`http://127.0.0.1:${port}${url}`, {
		method,
		headers,
		body: headers['content-type'] && JSON.stringify(proof.body),
		signal: AbortSignal.timeout(60_000),
	});
	const text = await response.text();
	if (response.status === 401) throw new Error(`${request}: the server refused the password`);
	return served(request, response.status, text, proof);
}

async function started(child) {
	for (let tries = 0; tries < 300; tries += 1) {
		if (child.exitCode !== null) throw new Error(`the server stopped with ${child.exitCode}`);
		const answer = await fetch(`http://127.0.0.1:${port}/`).catch(() => null);
		if (answer) return;
		await sleep(100);
	}
	throw new Error(`the server did not answer on port ${port}`);
}

/** Asks every request of every area, one after the other: the server changes as it is asked. */
async function measure(password) {
	const measured = [];
	for (const [area, requests] of Object.entries(areas)) {
		const missing = [];
		for (const request of requests) {
			if (!(await ask(password, request))) missing.push(request);
		}
		measured.push({ area, total: requests.length, served: requests.length - missing.length, missing });
	}
	return measured;
}

const dataDir = mkdtempSync(join(tmpdir(), 'edgewit-parity-'));
const password = `Aa1-${randomUUID()}`;
// Some requests need a permission that `all_access` leaves out, and that only files give.
const configDir = join(dataDir, 'security');
mkdirSync(configDir);
const roles = { keeper: { cluster_permissions: ['restapi:admin/allowlist', 'restapi:admin/config/update', 'restapi:admin/nodesdn'] } };
const mappings = { keeper: { users: ['admin'] }, all_access: { backend_roles: ['admin'] } };
for (const [file, type, entries] of [
	['roles.yml', 'roles', roles],
	['roles_mapping.yml', 'rolesmapping', mappings],
]) {
	writeFileSync(join(configDir, file), JSON.stringify({ _meta: { type, config_version: 2 }, ...entries }));
}
const child = spawn(server, {
	env: {
		EDGEWIT_SECURITY__CONFIG_DIR: configDir,
		// OpenSearch answers `api/nodesdn` only with it as well.
		EDGEWIT_SECURITY__NODES_DN_DYNAMIC_CONFIG_ENABLED: 'true',
		EDGEWIT_DATA_DIR: dataDir,
		EDGEWIT_BIND: `127.0.0.1:${port}`,
		EDGEWIT_LOG__LEVEL: 'error',
		OPENSEARCH_INITIAL_ADMIN_PASSWORD: password,
	},
	stdio: 'inherit',
});
const stopped = new Promise((done) => child.once('exit', done).once('error', done));
try {
	await started(child);
	const measured = await measure(password);
	const sum = (key) => measured.reduce((all, area) => all + area[key], 0);
	const result = { opensearch, spec, total: sum('total'), served: sum('served'), areas: measured };
	writeFileSync(target, `${JSON.stringify(result, null, '\t')}\n`);
	console.log(`Edgewit answers ${result.served} of the ${result.total} requests of OpenSearch ${opensearch}`);
} finally {
	child.kill();
	await stopped;
	rmSync(dataDir, { recursive: true, force: true });
}
