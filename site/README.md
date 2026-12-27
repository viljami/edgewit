# Edgewit website

The GitHub Pages site: docs, blog (release notes, plans and examples) and the API reference. Built with
[Astro Starlight](https://starlight.astro.build/), [starlight-blog](https://github.com/HiDeoo/starlight-blog) and
[starlight-openapi](https://github.com/HiDeoo/starlight-openapi).

```sh
cd site
npm ci
npm run dev        # http://localhost:4321/edgewit/
npm run build      # static site in dist/
```

## Where things are

| What | Where |
|---|---|
| Docs pages | `src/content/docs/{getting-started,guides,reference,project}/` |
| Blog posts and examples | `src/content/docs/blog/` (an example is a post tagged `example`) |
| What each release brought | `src/content/releases/`, one file for each change; the releases page is built from them |
| The compatibility page's tables | `src/content/tables/`, with a blank line between the rows |
| Sidebar, site URL | `astro.config.mjs` |
| Benchmark numbers | `src/generated/benchmark.json`, generated; rendered by `src/components/` |
| API reference | generated from `openapi/edgewit.json` |
| OpenSearch API parity | `src/generated/parity.json`, generated; shown on the home page, the compatibility page and the README's badge (`parity.svg`) |

## Updating generated content

The API reference, the parity with OpenSearch's API and the benchmark numbers are not written by hand.

- **API reference:** `npm run openapi` builds the server, starts it on a temporary data directory, saves
  `GET /_edgewit/openapi.json` to `openapi/edgewit.json`, and tidies it for the site (tags, unique operation ids,
  short summaries). To improve a description, change the handler's doc comment in `crates/edgewit`.
- **OpenSearch API parity:** `npm run openapi` also runs `scripts/parity.mjs` (`npm run parity` alone, after a
  `cargo build`). It starts the server, sends it every request of OpenSearch's official specification and counts those
  that a handler answers. So a new endpoint raises the number by itself. The list of requests is
  `openapi/opensearch-operations.json`. When Edgewit follows a new OpenSearch version, write it anew with
  `scripts/opensearch-operations.py`, and give a new area its name in `src/components/parity.ts`.
- **Benchmark numbers:** after a new `bench/compare/results/*.md` lands and `docs/benchmarks.md` links it as "The
  latest is ...", run `npm run bench`. The release post, the benchmarks page and the home page read every number from
  the JSON it writes. To use other files: `node scripts/bench-to-json.mjs <latest.md> [<baseline.md>]` (paths from the
  repository root). Ingest and memory numbers come from the newest of the two files that has an ingest table.

CI does all of this before every build, so a deployed site always matches the commit it was built from.

## Adding a change to the releases page

Never edit the tables from 6.x on. Add a file to `src/content/releases/`, named after the change, such as
`data-streams.md`. Two pull requests then never touch the same lines:

```md
---
version: vNEXT
---

[Data streams](../../blog/data-streams/), with rollover
```

The release pull request replaces the version. Changes that ship together share a row, in the order of their file
names. A new major version adds its own section and its row in the first table to
`src/content/docs/project/releases.mdx`, and moves `latest` to that section.

## Changing a list that many pull requests change

Git merges two changes cleanly when an unchanged line lies between them, so rows and items have a blank line between
them in `src/content/tables/*.md` and in `src/content/docs/project/roadmap.md`. Keep it. Put a new row beside the ones
on its subject, not at the end, where the next pull request puts its own. Every numbered item on the roadmap starts
with `1.`; the page counts them.

## Publishing

The `Pages` workflow builds the site and checks its links on every pull request that touches it, and publishes on every
push to `main` that changes `site/`, `crates/edgewit/`, `docs/benchmarks.md` or `bench/compare/results/`. The repository's
Settings > Pages > Source must be "GitHub Actions". The site links to GitHub Discussions and private vulnerability
reporting, so keep both on.

Name a version that is not released yet `vNEXT`; the release pull request replaces it.
