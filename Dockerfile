# Build stage
FROM rust:1.85-slim-bookworm AS builder

WORKDIR /build

# Copy manifests
COPY Cargo.toml Cargo.lock ./
COPY crates/webgate-core/Cargo.toml crates/webgate-core/
COPY crates/webgate-browser/Cargo.toml crates/webgate-browser/
COPY crates/webgate-providers/Cargo.toml crates/webgate-providers/
COPY crates/webgate-connectors/Cargo.toml crates/webgate-connectors/
COPY crates/webgate-runtime/Cargo.toml crates/webgate-runtime/
COPY crates/webgate-api/Cargo.toml crates/webgate-api/
COPY crates/webgate-cli/Cargo.toml crates/webgate-cli/

# Build dependencies (cached layer)
RUN mkdir -p crates/webgate-core/src && \
    echo "fn main() {}" > crates/webgate-core/src/main.rs && \
    cargo build --release --package webgate-cli && \
    rm -rf crates/*/src

# Copy actual source
COPY crates/ crates/

# Build application
RUN cargo build --release --package webgate-cli

# Runtime stage
FROM debian:bookworm-slim

RUN apt-get update && \
    apt-get install -y ca-certificates && \
    rm -rf /var/lib/apt/lists/*

RUN useradd -r -s /bin/false webgate

WORKDIR /app

COPY --from=builder /build/target/release/webgate /app/webgate

USER webgate

EXPOSE 8787

HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["/app/webgate", "doctor"] || exit 1

ENTRYPOINT ["/app/webgate"]
CMD ["serve", "--host", "0.0.0.0", "--port", "8787"]