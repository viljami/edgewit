//! The ingestion sidecar end to end (ADR 0030): a real NATS server with `JetStream` and a real Apache Iggy server in
//! Docker, an Edgewit of each test's own from `EDGEWIT_IMAGE` (default: the published image), and this crate's
//! `edgewit-sidecar` binary as a local process, all on the host network. Each test `kill -9`s the sidecar and Edgewit
//! in the middle of a stream and checks that every message arrives exactly once. Needs Docker; run with
//! `cargo test --manifest-path crates/edgewit-sidecar/Cargo.toml` (see README.md).
//!
//! `NATS_IMAGE` and `IGGY_IMAGE` override the brokers' images.

mod docker;
mod edgewit;
mod iggy;
mod nats;
mod scenario;
mod sidecar;
