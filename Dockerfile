# syntax=docker/dockerfile:1
# Built natively per architecture in CI (amd64 and arm64 runners; no emulation).
# Must match rust-toolchain.toml.
ARG RUST_VERSION=1.97.0

# Dependencies build in their own layer (cargo-chef), so a change to Edgewit's own code reuses
# the cached dependency build and recompiles only the workspace crates. CI keeps the layers in
# the GitHub Actions cache (cache-to mode=max).
FROM rust:${RUST_VERSION}-slim-bookworm AS chef
# Pinned: bump deliberately.
RUN cargo install cargo-chef --version 0.1.78 --locked
WORKDIR /src

# The recipe lists only manifests and lockfile, so it changes only when dependencies do.
FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /src/recipe.json recipe.json
RUN cargo chef cook --release --locked -p edgewit --recipe-path recipe.json
# Only what the build reads: the workspace manifests and the crates. Every crate is copied because
# the workspace lists them by glob, so Cargo needs each one's manifest.
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN cargo build --release --locked -p edgewit && cp target/release/edgewit /edgewit

FROM debian:bookworm-slim
RUN groupadd -r edgewit && useradd -r -g edgewit -s /usr/sbin/nologin edgewit \
    && mkdir -p /data && chown edgewit:edgewit /data
COPY --from=builder /edgewit /usr/local/bin/edgewit
# The ingestion sidecar (crates/edgewit-sidecar, ADR 0030) is disabled: an example, not built into this image.
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
ENV EDGEWIT_DATA_DIR=/data
# OpenSearch's default port, so existing clients work unchanged.
EXPOSE 9200
VOLUME ["/data"]
ENTRYPOINT ["docker-entrypoint.sh"]
CMD ["edgewit"]
