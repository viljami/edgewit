# 0069. `s3` repositories

Status: accepted. Spec §5 (snapshots) and §6. Builds on ADR 0068 (repository stores).
Sixth part of milestone C10 ("snapshots v2") of the clustering plan.

## Context

A snapshot that lives on the same disks as the cluster is no backup, and a shared file system is rare at the edge.
OpenSearch's `repository-s3` plugin writes snapshots to Amazon S3 and to the many stores that speak its API (MinIO,
Ceph, Cloudflare R2, Garage). The clustering plan left open whether to use the AWS SDK or Edgewit's own signed
requests; the SDK pulls in a large tree and a second TLS stack.

## Decision

- **A new crate, `edgewit-objectstore`**, with Edgewit's own client. It signs requests with AWS Signature Version 4
  (HMAC-SHA256 from ring, the crypto Edgewit already ships) and sends them with hyper and rustls, as the transport
  does. Trusted authorities are the system's (`rustls-native-certs`); the image copies `ca-certificates.crt` from
  the build image. The signer is checked against AWS's published examples.
- **`S3Store`** implements `Store` (ADR 0068): `GET`, `PUT`, `HEAD`, `DELETE`, `ListObjectsV2` (with `delimiter=/`
  for `children`, following continuation tokens), and `touch` as a copy onto itself with its metadata replaced,
  which renews `LastModified` for the chunk grace period.
- **Settings:** `bucket` (required), `base_path`, `region` (default `us-east-1`), `endpoint` (a host or a URL),
  `protocol` and `path_style_access`. OpenSearch reads the last four from `s3.client.<name>.*` node settings; Edgewit
  has none of those, so they are repository settings.
- **Credentials come from the environment only:** `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and
  `AWS_SESSION_TOKEN`, read at startup and never written anywhere. A repository with `access_key`, `secret_key` or
  `session_token` among its settings is refused, since its settings go into `repositories.json` and the cluster
  state. `Debug` of the credentials never shows the secret.
- **`edgewit-core` stays free of HTTP.** `Repositories` gets a `Remote` that opens the types other than `fs`; the
  server installs `edgewit_objectstore::Remote::from_env()` at startup.
- Store calls run on blocking threads, as every snapshot step does, and wait on the Tokio runtime there.
- No Cargo feature: hyper, rustls and ring are already in the image, so the crate adds little to it.

## Consequences

- Snapshots go to S3, MinIO or R2 with the same API as an `fs` repository, incremental and in the background.
- IAM roles from instance metadata, `s3.client.<name>` names and server-side encryption settings are not supported
  yet. `gcs` and `azure` repositories follow as more `Store`s in the same crate.
