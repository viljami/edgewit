# 0070. `azure` repositories

Status: accepted. Spec §5 (snapshots) and §6. Builds on ADR 0068 (repository stores) and ADR 0069 (`s3`).
Seventh part of milestone C10 ("snapshots v2") of the clustering plan.

## Context

OpenSearch's `repository-azure` plugin writes snapshots to Azure Blob Storage. Edgewit already has its own signed
object-store client for `s3` (ADR 0069); the Azure SDK for Rust would add a large dependency tree for a handful of
REST calls.

## Decision

- **`AzureStore`** in `edgewit-objectstore` implements `Store` with the Blob service REST API (version
  `2021-08-06`): Get Blob, Put Blob (block blobs), Get Blob Properties, Delete Blob, List Blobs (`delimiter=/` for
  `children`, following `NextMarker`), and `touch` as Set Blob Metadata, which renews `Last-Modified` for the chunk
  grace period.
- **Shared Key signing** (HMAC-SHA256 with the account key, from ring), built as the service specifies: the verb, the
  eleven standard headers, the sorted `x-ms-*` headers, then `/<account><path>` and the sorted query parameters.
- **Settings:** `container` (default `opensearch-snapshots`, as OpenSearch), `base_path`, `endpoint` and
  `endpoint_suffix`. An endpoint's path comes before the container, so Azurite's `http://host:10000/devstoreaccount1`
  works. OpenSearch reads the endpoint settings from `azure.client.<name>.*` node settings; Edgewit has none, so they
  are repository settings.
- **Credentials come from the environment only:** `AZURE_STORAGE_ACCOUNT` and `AZURE_STORAGE_KEY`, as for `s3`. A
  repository with `account`, `key` or `sas_token` among its settings is refused. `Debug` never shows the key.
- The XML helpers the `s3` listing used move to a shared `xml` module.

## Consequences

- Snapshots go to Azure Blob Storage or Azurite with the same API as the other repositories. Checked by unit tests,
  an integration test against a fake service that verifies every signature, and by hand against Azurite.
- SAS tokens, managed identities, secondary locations and `azure.client.<name>` names are not supported yet. `gcs`
  repositories follow.
