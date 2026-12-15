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
| Sidebar, site URL | `astro.config.mjs` |
| Benchmark numbers | `src/generated/benchmark.json`, generated; rendered by `src/components/` |
| API reference | generated from `openapi/edgewit.json` |

## Updating generated content

Neither the API reference nor the benchmark numbers are written by hand.

- **API reference:** `npm run openapi` builds the server, starts it on a temporary data directory, saves
  `GET /_edgewit/openapi.json` to `openapi/edgewit.json`, and tidies it for the site (tags, unique operation ids,
  short summaries). To improve a description, change the handler's doc comment in `crates/edgewit`.
- **Benchmark numbers:** after a new `bench/compare/results/*.md` lands and `docs/benchmarks.md` links it as "The
  latest is ...", run `npm run bench`. The release post, the benchmarks page and the home page read every number from
  the JSON it writes. To use other files: `node scripts/bench-to-json.mjs <latest.md> [<baseline.md>]` (paths from the
  repository root). Ingest and memory numbers come from the newest of the two files that has an ingest table.

CI does both before every build, so a deployed site always matches the commit it was built from.

## Publishing

Nothing is published on push. The `Pages` workflow builds the site on pull requests that touch it; to publish, run
the workflow by hand on `main` from the Actions tab. The repository's Settings > Pages > Source must be "GitHub
Actions".

Before the first release:

- Set the post dates in `src/content/docs/blog/*.mdx` to the release day.
- Run a fresh benchmark with ingest (`edgewit-bench compare` without `--skip-ingest`), so memory and ingest numbers
  come from the released version, then `npm run bench`.
- Turn on GitHub Discussions and private vulnerability reporting; the site links to both.
- `blog/example-vector-logs.mdx` is a draft (not built) until Edgewit accepts the `timeout` parameter on `_bulk`.
