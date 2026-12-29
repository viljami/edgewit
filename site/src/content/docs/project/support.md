---
title: Support and security
description: Which Edgewit versions get fixes, what a version number promises, how to report a vulnerability, and what nobody promises you.
---

Edgewit is an open-source project with one maintainer. This page says what you can rely on when you run it, and what you
cannot.

## Which versions get fixes

The newest release, and only that one. Fixes are not ported to older versions, so staying safe means upgrading:

- **Patch and minor versions** (24.0.1, 24.1.0) are safe to take as they are.
- **A major version** changes something you may rely on. Each has a page that says what, how to find out whether it affects
  you, and what to do, such as [Upgrading to 34.0](../upgrading-to-34/).
- **A cluster upgrades [node by node](../../guides/upgrading-a-cluster/)** while it is in use. CI tests the step from the
  last release under load.
- **Going back** needs a [snapshot](../../guides/backups/): an older release refuses to start on newer data.

New releases are on [GitHub](https://github.com/viljami/edgewit/releases), where you can subscribe to them, and on the
[releases page](../releases/).

## What nobody promises

- There is no paid support, no response time and no certification such as SOC 2 or FIPS.
- There is one maintainer. The licence is [MIT](https://github.com/viljami/edgewit/blob/main/LICENSE), so you may keep and
  change your own copy.
- Your data has a way out: `_reindex` on an OpenSearch [reads from Edgewit](../../guides/moving-from-opensearch/), and a rule can
  [forward every change](../../guides/forwarding/) to one.

## Reporting a vulnerability

Report it privately through
[GitHub's vulnerability reporting](https://github.com/viljami/edgewit/security/advisories/new), not in a public issue.
[`SECURITY.md`](https://github.com/viljami/edgewit/blob/main/SECURITY.md) says what counts as one.

## How Edgewit is checked

Every change passes these before it is merged:

- compatibility tests against a real OpenSearch, on amd64 and arm64;
- clusters that lose nodes, network links and disk space while they take writes, with every acknowledged write counted
  afterwards;
- known advisories, licences and the source of every shipped dependency;
- a scan for secrets in every commit.

Every night, small breaks are put in the code to find tests that would not notice them.
