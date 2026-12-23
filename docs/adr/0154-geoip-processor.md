# 0154. The `geoip` ingest processor

Status: accepted. Spec §5 (Ingest pipelines). Builds on ADR 0042 and ADR 0153.

## Context

OpenSearch's `geoip` processor adds the country, region, city and coordinates of an IP address, or the network it belongs
to, so that access logs can be drawn on a map. It reads MaxMind's GeoLite2 databases, 73 MB that come with OpenSearch.
MaxMind's licence asks everyone who passes them on to replace old copies within 30 days, which an image that people run for
years cannot do. <https://docs.opensearch.org/3.10/ingest-pipelines/processors/geoip/>

## Decision

- **The operator brings the databases.** Edgewit reads `.mmdb` files from `ingest.geoip.database_path`, OpenSearch's name
  for the setting, or `<data_dir>/ingest-geoip`. `database_file` names a file there, `GeoLite2-City.mmdb` by default. Only
  files of that directory are opened, so a pipeline cannot reach others.
- **City, country and ASN databases**, told apart by the end of their type as OpenSearch does it.
- **`maxminddb` (ISC licence, 2 new crates with its own dependency) reads the format.** Its memory mapping is an `unsafe` function, which
  this workspace forbids, so tantivy's `MmapDirectory` maps the files. A database costs the pages that lookups touch: 3,000
  IPv6 and 6,000 IPv4 addresses looked up in all three files brought in 36 MB.
- **A stored pipeline that no longer parses stays.** Before, a node left it out with a warning, and the next change of any
  pipeline removed it from disk. A missing database makes that likely. As in OpenSearch, it is still listed, and its
  documents fail with "pipeline with id [...] could not be loaded" and the reason.
- **`edgewit-testkit-mmdb` writes small databases** for the tests. OpenSearch 3.10.1 read one of them, and the tests hold
  its answers.

## Consequences

- 9,000 random addresses gave the fields OpenSearch 3.10.1 gives, from its own City, Country and ASN files.
- A cluster needs the files on every node that runs pipelines. A node without them refuses the documents.
- A new version of a file is read after a restart, or when the pipeline is stored again. It must replace the old one by a
  rename: a file that is cut short while it is mapped ends the process.
- **Divergences:** OpenSearch caches answers by address alone, so two databases of one kind get each other's; Edgewit looks
  each address up. A damaged file is a 400, not a 500. The setting `ingest.geoip.cache_size` does not exist.
