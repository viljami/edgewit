// @ts-check
import starlight from '@astrojs/starlight';
import { defineConfig } from 'astro/config';
import starlightBlog from 'starlight-blog';
import starlightOpenAPI, { openAPISidebarGroups } from 'starlight-openapi';

// The GitHub Pages address. A project site lives under /<repository>/.
const site = 'https://viljami.github.io';
const base = '/edgewit';
const repository = 'https://github.com/viljami/edgewit';

export default defineConfig({
	site,
	base,
	integrations: [
		starlight({
			title: 'Edgewit',
			description:
				'A small, durable, OpenSearch-compatible search and analytics server for private networks and edge devices.',
			logo: { src: './src/assets/logo.svg', replacesTitle: false },
			favicon: '/favicon.svg',
			social: [
				{ icon: 'github', label: 'GitHub', href: repository },
				{ icon: 'comment-alt', label: 'Discussions', href: `${repository}/discussions` },
			],
			editLink: { baseUrl: `${repository}/edit/main/site/` },
			lastUpdated: true,
			customCss: ['./src/styles/custom.css'],
			plugins: [
				starlightBlog({
					title: 'Blog',
					postCount: 10,
					recentPostCount: 8,
					authors: {
						edgewit: { name: 'The Edgewit team', url: repository },
					},
				}),
				starlightOpenAPI([
					{
						base: 'api',
						schema: './openapi/edgewit.site.json',
						sidebar: { label: 'API reference', collapsed: true, operations: { badges: true } },
					},
				]),
			],
			sidebar: [
				{
					label: 'Getting started',
					items: [
						{ label: 'Why Edgewit', slug: 'getting-started/introduction' },
						{ label: 'Can you adopt Edgewit?', slug: 'getting-started/adopting' },
						{ label: 'Quick start', slug: 'getting-started/quick-start' },
						{ label: 'Installation', slug: 'getting-started/installation' },
					],
				},
				{
					label: 'Guides',
					items: [
						{ label: 'Configuration', slug: 'guides/configuration' },
						{ label: 'Authentication', slug: 'guides/authentication' },
						{ label: 'Users and roles', slug: 'guides/users-and-roles' },
						{ label: 'Single sign-on', slug: 'guides/single-sign-on' },
						{ label: 'Certificates, Kerberos and proxies', slug: 'guides/more-ways-to-sign-in' },
						{ label: 'Encryption on disk', slug: 'guides/encryption' },
						{ label: 'Audit logs', slug: 'guides/audit-logs' },
						{ label: 'Mappings', slug: 'guides/mappings' },
						{ label: 'Parents and children', slug: 'guides/parents-and-children' },
						{ label: 'Saved searches and alerts', slug: 'guides/saved-searches' },
						{ label: 'Custom analyzers', slug: 'guides/custom-analyzers' },
						{ label: 'Templates for new indices', slug: 'guides/index-templates' },
						{ label: 'Sorting', slug: 'guides/sorting' },
						{ label: 'Dates and numbers in hits', slug: 'guides/formats-in-hits' },
						{ label: 'Search templates', slug: 'guides/search-templates' },
						{ label: 'Search pipelines', slug: 'guides/search-pipelines' },
						{ label: 'SQL and PPL', slug: 'guides/sql' },
						{ label: 'Several fields at once', slug: 'guides/several-fields' },
						{ label: 'Rank by parts of words', slug: 'guides/ranking-by-parts-of-words' },
						{ label: 'The newest and the nearest first', slug: 'guides/newest-and-nearest' },
						{ label: 'Values from documents', slug: 'guides/values-from-documents' },
						{ label: 'Similar documents', slug: 'guides/similar-documents' },
						{ label: 'Words near each other', slug: 'guides/words-near-each-other' },
						{ label: 'Search as you type', slug: 'guides/search-as-you-type' },
						{ label: 'Vector search', slug: 'guides/vector-search' },
						{ label: 'Search by meaning', slug: 'guides/semantic-search' },
						{ label: 'Words that a model finds', slug: 'guides/sparse-search' },
						{ label: 'Models over the network', slug: 'guides/models' },
						{ label: 'Rank with a model', slug: 'guides/reranking' },
						{ label: 'Ask a model anything', slug: 'guides/ask-a-model' },
						{ label: 'Models inside Edgewit', slug: 'guides/models-inside-edgewit' },
						{ label: 'Highlighting', slug: 'guides/highlighting' },
						{ label: 'The words of a document', slug: 'guides/words-of-a-document' },
						{ label: 'Aggregations', slug: 'guides/aggregations' },
						{ label: 'How a query is read', slug: 'guides/how-a-query-is-read' },
						{ label: 'Measuring a ranking', slug: 'guides/measuring-a-ranking' },
						{ label: 'Slow searches', slug: 'guides/slow-searches' },
						{ label: 'Searches that take a while', slug: 'guides/long-searches' },
						{ label: 'Index definition files', slug: 'guides/index-definitions' },
						{ label: 'Streaming data in', slug: 'guides/ingestion' },
						{ label: 'Metrics from devices', slug: 'guides/metrics' },
						{ label: 'Transforms', slug: 'guides/transforms' },
						{ label: 'Following an index', slug: 'guides/change-feed' },
						{ label: 'Moving from OpenSearch', slug: 'guides/moving-from-opensearch' },
						{ label: 'Forwarding to OpenSearch', slug: 'guides/forwarding' },
						{ label: 'Alerting', slug: 'guides/alerting' },
						{ label: 'Anomaly detection', slug: 'guides/anomaly-detection' },
						{ label: 'Notifications', slug: 'guides/notifications' },
						{ label: 'Plugins', slug: 'guides/plugins' },
						{ label: 'Running a cluster', slug: 'guides/clustering' },
						{ label: 'Upgrading a cluster', slug: 'guides/upgrading-a-cluster' },
						{ label: 'Connecting clusters', slug: 'guides/remote-clusters' },
						{ label: 'Backups', slug: 'guides/backups' },
						{ label: 'Tables in the terminal', slug: 'guides/cat' },
						{ label: 'Using OpenSearch clients and tools', slug: 'guides/clients' },
						{ label: 'Examples', link: '/blog/tags/example/' },
					],
				},
				{
					label: 'Reference',
					items: [
						{ label: 'Developer deep dive', slug: 'reference/deep-dive' },
						{ label: 'OpenSearch compatibility', slug: 'reference/compatibility' },
						{ label: 'Durability', slug: 'reference/durability' },
						{ label: 'Benchmarks', slug: 'reference/benchmarks' },
					],
				},
				...openAPISidebarGroups,
				{
					label: 'Project',
					items: [
						{ label: 'Releases', slug: 'project/releases' },
						{ label: 'Roadmap', slug: 'project/roadmap' },
						{ label: 'Upgrading to 3.0', slug: 'project/upgrading-to-3' },
						{ label: 'Upgrading to 4.0', slug: 'project/upgrading-to-4' },
						{ label: 'Upgrading to 5.0', slug: 'project/upgrading-to-5' },
						{ label: 'Upgrading to 6.0', slug: 'project/upgrading-to-6' },
						{ label: 'Upgrading to 7.0', slug: 'project/upgrading-to-7' },
						{ label: 'Upgrading to 8.0', slug: 'project/upgrading-to-8' },
						{ label: 'Upgrading to 9.0', slug: 'project/upgrading-to-9' },
						{ label: 'Upgrading to 10.0', slug: 'project/upgrading-to-10' },
						{ label: 'Upgrading to 11.0', slug: 'project/upgrading-to-11' },
						{ label: 'Upgrading to 12.0', slug: 'project/upgrading-to-12' },
						{ label: 'Upgrading to 13.0', slug: 'project/upgrading-to-13' },
						{ label: 'Upgrading to 14.0', slug: 'project/upgrading-to-14' },
						{ label: 'Upgrading to 15.0', slug: 'project/upgrading-to-15' },
						{ label: 'Upgrading to 16.0', slug: 'project/upgrading-to-16' },
						{ label: 'Upgrading to 17.0', slug: 'project/upgrading-to-17' },
						{ label: 'Upgrading to 18.0', slug: 'project/upgrading-to-18' },
						{ label: 'Upgrading to 19.0', slug: 'project/upgrading-to-19' },
						{ label: 'Upgrading to 20.0', slug: 'project/upgrading-to-20' },
						{ label: 'Upgrading to 22.0', slug: 'project/upgrading-to-22' },
						{ label: 'Upgrading to 21.0', slug: 'project/upgrading-to-21' },
						{ label: 'Support and security', slug: 'project/support' },
						{ label: 'Contributing and discussion', slug: 'project/contributing' },
					],
				},
			],
		}),
	],
});
