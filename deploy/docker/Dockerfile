# syntax=docker/dockerfile:1.7
# Multi-stage reproducible minimal container image for Comfort Server

FROM rust:1.89-bookworm AS builder
WORKDIR /src

COPY Cargo.toml Cargo.lock rust-toolchain.toml LICENSE ./
COPY crates ./crates
COPY adapters ./adapters
COPY examples ./examples
COPY benches ./benches
COPY tools/comfort-cli ./tools/comfort-cli
COPY tools/loadlab ./tools/loadlab

RUN cargo build --release --locked -p comfort-example-https-gateway \
    && cargo build --release --locked -p comfort-example-minimal-server

FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 comfort \
    && useradd --system --uid 10001 --gid 10001 --create-home --shell /usr/sbin/nologin comfort

LABEL org.opencontainers.image.licenses="LicenseRef-A2NC-1.0"
WORKDIR /var/lib/comfort
COPY --from=builder /src/LICENSE /usr/share/licenses/comfort/LICENSE
COPY --from=builder /src/target/release/comfort-example-https-gateway /usr/local/bin/comfort-gateway
COPY --from=builder /src/target/release/comfort-example-minimal-server /usr/local/bin/comfort-minimal

USER 10001:10001

# Public HTTPS (8443), UDP/TCP gameplay (17091). Loopback admin (9100) stays unexposed externally.
EXPOSE 8443/tcp 17091/tcp 17091/udp

HEALTHCHECK --interval=15s --timeout=3s --start-period=5s --retries=3 \
    CMD curl -fsS http://127.0.0.1:9100/healthz || exit 1

ENTRYPOINT ["/usr/local/bin/comfort-gateway"]
