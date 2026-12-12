#!/bin/bash
set -euo pipefail

# WebGate release build script
# Builds optimized release binary and creates distribution package

VERSION="${1:-0.1.0}"
TARGET="x86_64-unknown-linux-gnu"
ARTIFACT_DIR="dist"

echo "Building WebGate v${VERSION} for ${TARGET}"

# Clean previous builds
rm -rf "${ARTIFACT_DIR}"
mkdir -p "${ARTIFACT_DIR}"

# Build release binary
cargo build --release --package webgate-cli --target "${TARGET}"

# Create distribution package
PACKAGE_NAME="webgate-${VERSION}-${TARGET}"
PACKAGE_DIR="${ARTIFACT_DIR}/${PACKAGE_NAME}"

mkdir -p "${PACKAGE_DIR}/bin"
mkdir -p "${PACKAGE_DIR}/config"
mkdir -p "${PACKAGE_DIR}/systemd"

# Copy binary
cp "target/${TARGET}/release/webgate" "${PACKAGE_DIR}/bin/"

# Copy configuration
cp config/*.toml "${PACKAGE_DIR}/config/" 2>/dev/null || true

# Copy systemd service
cp deploy/systemd/webgate.service "${PACKAGE_DIR}/systemd/"

# Create README
cat > "${PACKAGE_DIR}/README.txt" <<EOF
WebGate v${VERSION}
==================

Self-hosted web AI gateway and research runtime.

Installation:
1. Copy bin/webgate to /usr/local/bin/
2. Copy config/ to /etc/webgate/
3. Copy systemd/webgate.service to /etc/systemd/system/
4. Run: sudo systemctl daemon-reload
5. Run: sudo systemctl enable webgate
6. Run: sudo systemctl start webgate

Usage:
  webgate serve --host 127.0.0.1 --port 8787
  webgate mcp
  webgate doctor

Documentation: https://github.com/aliasfoxkde/WebGate
EOF

# Create tarball
cd "${ARTIFACT_DIR}"
tar -czf "${PACKAGE_NAME}.tar.gz" "${PACKAGE_NAME}"
cd ..

echo "Release package created: ${ARTIFACT_DIR}/${PACKAGE_NAME}.tar.gz"