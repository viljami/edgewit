# syntax=docker/dockerfile:1
# Built natively per architecture in CI (amd64 and arm64 runners; no emulation).
# Must match rust-toolchain.toml. Both base images are pinned by digest as well as by tag, so a tag moved to other
# content cannot change what is built; Dependabot (`.github/dependabot.yml`) proposes new digests.
ARG RUST_VERSION=1.97.0

# Dependencies build in their own layer (cargo-chef), so a change to Edgewit's own code reuses
# the cached dependency build and recompiles only the workspace crates. CI keeps the layers in
# the GitHub Actions cache (cache-to mode=max).
FROM rust:${RUST_VERSION}-slim-trixie@sha256:686a437ead83701e8f871e66e838c3ec55f46b5fc235b025756396ac823bdc51 AS chef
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

# Debian 13 (trixie), the current stable release. Security fixes arrive as new digests of the pinned image, which
# Dependabot proposes; an `apt-get upgrade` here would copy every upgraded package into a second layer.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
RUN groupadd -r edgewit && useradd -r -g edgewit -s /usr/sbin/nologin edgewit \
    && mkdir -p /data && chown edgewit:edgewit /data
COPY --from=builder /edgewit /usr/local/bin/edgewit
# The authorities HTTPS to an s3 repository trusts (ADR 0069), from the build image's ca-certificates.
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
# The ingestion sidecar (crates/edgewit-sidecar, ADR 0030) is disabled: an example, not built into this image.
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
ENV EDGEWIT_DATA_DIR=/data
# The allocator gives freed memory back after 10 ms, not a second: under many large writes a node with little memory
# would otherwise be killed for memory it no longer uses (ADR 0131).
ENV MIMALLOC_PURGE_DELAY=10
# No pages of 2 MB for the heap: most of each stayed empty, and searches held 74 MB instead of 16 (ADR 0477).
ENV MIMALLOC_ALLOW_THP=0
# OpenSearch's default port, so existing clients work unchanged.
EXPOSE 9200
VOLUME ["/data"]
ENTRYPOINT ["docker-entrypoint.sh"]
CMD ["edgewit"]
