# 0071. `gcs` repositories

Status: accepted. Spec §5 (snapshots) and §6. Builds on ADR 0068 (repository stores), 0069 (`s3`) and 0070 (`azure`).
Last part of milestone C10 ("snapshots v2") of the clustering plan.

## Context

OpenSearch's `repository-gcs` plugin writes snapshots to Google Cloud Storage with a service account. Google's Rust
clients pull in a large tree; the object calls and the service account token flow are a handful of HTTPS requests.

## Decision

- **`GcsStore`** in `edgewit-objectstore` implements `Store` with the Cloud Storage JSON API: object media download,
  simple upload (`uploadType=media`), metadata, delete and list (`delimiter=/` for `children`, following
  `nextPageToken`), and `touch` as a metadata patch, which renews `updated` for the chunk grace period.
- **Service account tokens:** a JWT (RS256, signed with the account's PKCS #8 RSA key through ring) with the
  `devstorage.read_write` scope is exchanged at the key file's `token_uri` for an access token, sent as a bearer token.
  The token is shared by every `gcs` repository and renewed a minute before it expires.
- **Settings:** `bucket` (required, OpenSearch's "Setting [bucket] is empty for repository"), `base_path` and
  `endpoint` (an emulator or private endpoint). OpenSearch reads the endpoint from `gcs.client.<name>.*` node
  settings; Edgewit has none, so it is a repository setting.
- **Credentials come from the environment only:** `GOOGLE_APPLICATION_CREDENTIALS`, the path of the key file, as
  Google's own clients read it. A key file that cannot be used is logged at startup. A repository with
  `credentials_file` or `private_key` among its settings is refused. `Debug` never shows the key.
- What the three stores share moves into one module: the `base_path` mapping of keys, listing results, setting
  reads and the refusal of secret settings. Their integration tests share one test binary, `object_stores`.

## Consequences

- C10 is complete: snapshots go to a shared file system, S3, Azure Blob Storage or Cloud Storage with one API.
- Tests make the service account's RSA key when they run (the `rsa` dev-dependency), so no key is kept in the
  repository; the fake token URI checks each JWT's signature and claims.
- Metadata-server credentials (workload identity), user credentials and `gcs.client.<name>` names are not supported
  yet.
