# WG-023 - Reproducible multi-platform releases and containers

Priority: P2. Status: done.

Scope: tag-triggered release workflow building optimized binaries for
x86_64/aarch64 Linux and x86_64/aarch64 macOS, plus a reproducible Docker
build.

- `.github/workflows/release.yml`: quality gate, per-target release builds,
  tarball + sha256 artifacts, GitHub Release on `v*` tags.
- `deploy/Dockerfile`: `SOURCE_DATE_EPOCH=0` pins timestamps; workspace
  already uses `codegen-units = 1`, `lto = "thin"`, `strip = "symbols"`.

## Acceptance

- [x] `cargo fmt --all -- --check` passes.
- [x] `cargo clippy --workspace --all-targets -- -D warnings` passes.
- [x] `cargo test -p webgate-runtime -p webgate-api -p webgate-cli` passes.
- [x] Release workflow builds four targets and publishes on tags.
- [x] Docker build is reproducible (pinned timestamps, single codegen unit).

## Non-goals

- Signing/notarization of release artifacts.
- Container registry publishing (compose builds locally).