---
title: Contributing and discussion
description: Where to ask, propose and report, and how changes get into Edgewit.
---

Edgewit is MIT-licensed and developed in the open at
[github.com/viljami/edgewit](https://github.com/viljami/edgewit).

## Talk to us

- **Questions, ideas and use cases:** [GitHub Discussions](https://github.com/viljami/edgewit/discussions). Tell us
  what you run Edgewit on and what you need next: that orders the later items of the [roadmap](../roadmap/).
- **Bugs:** [open an issue](https://github.com/viljami/edgewit/issues/new) with the request, what Edgewit answered,
  and, if you can, what OpenSearch 3.10.1 answers to the same request. A difference from OpenSearch is a bug unless
  it is listed under [documented differences](../../reference/compatibility/#documented-differences).
- **Security issues:** please do not open a public issue. Use GitHub's
  [private vulnerability reporting](https://github.com/viljami/edgewit/security/advisories/new). See
  [Support and security](../support/).

## How changes are made

- **OpenSearch is the source of truth.** A new endpoint or behavior starts from the OpenSearch documentation, and its
  compatibility tests run against a real OpenSearch first.
- **One subject per pull request, with tests.** There is no limit on its size; there is one on files: no `.rs` file over
  500 lines. `make lint test` must pass: formatting, clippy pedantic with no suppressions, and no `unsafe`.
- **A test has to fail when the code is wrong.** Add, remove or edit a test, and run
  `make mutants FILES="<the source files it covers>"`: [`cargo mutants`](https://mutants.rs) breaks the code in small
  ways and lists the breaks no test notices. The same runs every night over new code and 1/28 of the rest.
- **A pull request merges when it is green on top of the current `main`.** If `main` has moved since the checks ran,
  `main` is brought into the pull request and the checks run again, because two changes that pass alone can break
  `main` together.
- **No version bumps in a PR.** A standing release PR, kept up to date by [release-plz](https://release-plz.dev),
  bumps the version and writes the [changelog](https://github.com/viljami/edgewit/blob/main/CHANGELOG.md), so pull
  requests never conflict on it. Say how big the change is with a `Semver: major`, `minor` or `patch` commit trailer
  or a conventional commit title (`feat:` is minor, `fix!:` is major; patch if you give neither), and write `vNEXT`
  where a page names the release your change ships in: the release PR fills in the number.
- **Releases are deliberate.** Merging the release PR tags `vX.Y.Z`, creates the GitHub release and publishes the
  image under that version. Merges in between share the next release.
- **The spec** in [`docs/spec.md`](https://github.com/viljami/edgewit/blob/main/docs/spec.md) says what Edgewit
  builds; architecture decisions are in [`docs/adr`](https://github.com/viljami/edgewit/tree/main/docs/adr).

## The website

This site lives in [`site/`](https://github.com/viljami/edgewit/tree/main/site). Every page has an "Edit page" link,
and a pull request is the way to fix a typo or add an example.
