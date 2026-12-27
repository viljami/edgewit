# 0441: The places of `ip2geo` come from an index

- Date: 2026-12-27
- Changes: [ADR 0154](0154-geoip-processor.md)

## Context

`geoip` reads MaxMind files that somebody copies to every node, and replaces every month. OpenSearch's `ip2geo` fetches its
database itself: a datasource names a manifest on a web server, and the cluster reads it again every few days. Edgewit
refused `ip2geo`, and a pipeline that uses it could not move over.

## Decision

- **A datasource is a document** of the hidden index `.scheduler-geospatial-ip2geo-datasource`, in the shape of OpenSearch's
  plugin, and **each database an index** `.geospatial-ip2geo-data.<name>.<uuid>` with a field of type `ip_range`. Replication,
  recovery and snapshots work as for any index, and no node needs a file.
- **One node does the reading:** the only one, or the cluster manager. A job looks every 10 seconds for datasources whose time
  has come, and a new datasource wakes it. It reads one database at a time.
- **A database never lies on the disk or in the memory as a whole.** The archive is unpacked while it arrives, and its lines
  are written in batches (`plugins.geospatial.ip2geo.datasource.batch_size`, at most 8 MiB). A new crate, `edgewit-ip2geo`,
  has the formats and the schedule, and neither fetches nor stores.
- **A database replaces the old one in a single step:** the datasource names the new index once it is complete. One that
  cannot be read, or lacks a field of the old one, changes nothing.
- **The processor asks for places as others ask models** (ADR 0341): the document waits, and the addresses of up to 256
  documents go into one `_msearch`.
- **The deny list has OpenSearch's name and default:** the networks of the machine and around it. It is checked for the
  manifest and the database, before each fetch, on the address that is then connected to. Redirects are not followed.
- **Rights are those of OpenSearch:** `cluster:admin/geospatial/datasource/{get,put,update,delete}`. Whoever may write
  through a pipeline needs none of them.

## Differences that stay

- An endpoint is `http` or `https`. OpenSearch also reads `file:` addresses, which would show files of the machine.
- Link-local addresses are denied always, whatever the list says: clouds keep the credentials of a machine there. An entry of the
  list that is no network is a 400, because it would deny nothing.
- An address that cannot be read is a 400 with `'x' is not an IP string literal.`, as with `geoip`. OpenSearch answers a 500 with
  the failed shards of its search.
- `_settings` takes an endpoint whose manifest has no `valid_for_in_days`. OpenSearch answers a 500.
- What is wrong in a manifest is told without its line and without names of Java classes.
- The index of the old database goes at once. OpenSearch removes it at the next run.
- `plugins.geospatial.ip2geo.processor.cache_size` is kept and changes nothing.

## Consequences

- The default endpoint is that of the OpenSearch project, so a datasource without `endpoint` calls a server on the internet.
  Nothing is fetched until somebody makes a datasource.
- Each write with an address costs a search in an index on one of the nodes, `geoip` only a look into a file. For the highest rates
  `geoip` stays the better one.
