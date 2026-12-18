# edgewit-sidecar (example, disabled)

**This crate is an example. It is not part of Edgewit:** it is excluded from the workspace (root `Cargo.toml`), CI
does not build or test it, and it is not in the Edgewit image. It is kept to show what a sidecar can do, and as a
starting point for later. Nothing here is a supported or stable interface.

`edgewit-sidecar nats|iggy` streams NATS JetStream or Apache Iggy into Edgewit's `_bulk`, following the ingestion
contract on the site ("Streaming data in"): each message is a `create` with an `_id` from its broker position, and is
acknowledged to its broker only after Edgewit acknowledged its document, so every message arrives once, also across
a `kill -9` of the sidecar or of Edgewit. Design: [ADR 0030](../../docs/adr/0030-sidecar-ingestion.md).

```sh
cargo build --release --manifest-path crates/edgewit-sidecar/Cargo.toml
crates/edgewit-sidecar/target/release/edgewit-sidecar --help    # lists the environment variables

# Unit tests, and the end-to-end tests: real NATS and Iggy in Docker, Edgewit from EDGEWIT_IMAGE
# (default: the published image).
cargo test --manifest-path crates/edgewit-sidecar/Cargo.toml
```
