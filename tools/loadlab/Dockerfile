# syntax=docker/dockerfile:1.7
FROM rust:1.89-bookworm AS build
WORKDIR /src
ENV RUSTUP_TOOLCHAIN=1.89.0
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY adapters ./adapters
COPY examples ./examples
COPY benches ./benches
COPY tools/comfort-cli ./tools/comfort-cli
COPY tools/loadlab ./tools/loadlab
RUN --mount=type=cache,target=/usr/local/cargo/registry cargo build --locked --release -p comfort-loadlab

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends procps && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/comfort-loadlab /usr/local/bin/comfort-loadlab
ENTRYPOINT ["/usr/local/bin/comfort-loadlab"]
