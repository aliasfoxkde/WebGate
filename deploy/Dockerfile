# syntax=docker/dockerfile:1

# Build stage: compile the optimized release binary.
FROM rust:1.85 AS builder
WORKDIR /build

# Copy manifests and sources, then build the whole workspace in release mode.
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --workspace

# Runtime stage: minimal image running as a non-root user.
FROM debian:bookworm-slim AS runtime
# ca-certificates is required by every outbound HTTPS connector; the slim
# image does not ship a trust store.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --uid 10001 webgate \
    && mkdir -p /data
WORKDIR /app
COPY --from=builder /build/target/release/webgate /usr/local/bin/webgate
USER webgate
VOLUME /data
EXPOSE 8787
ENTRYPOINT ["webgate"]
CMD ["serve"]