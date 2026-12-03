# syntax=docker/dockerfile:1
# Built natively per architecture in CI (amd64 and arm64 runners; no emulation).
# Must match rust-toolchain.toml.
ARG RUST_VERSION=1.97.0

FROM rust:${RUST_VERSION}-slim-bookworm AS builder
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p edgewit && cp target/release/edgewit /edgewit

FROM debian:bookworm-slim
RUN groupadd -r edgewit && useradd -r -g edgewit -s /usr/sbin/nologin edgewit \
    && mkdir -p /data && chown edgewit:edgewit /data
COPY --from=builder /edgewit /usr/local/bin/edgewit
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
ENV RUST_LOG=info \
    EDGEWIT_DATA_DIR=/data
# OpenSearch's default port, so existing clients work unchanged.
EXPOSE 9200
VOLUME ["/data"]
ENTRYPOINT ["docker-entrypoint.sh"]
CMD ["edgewit"]
