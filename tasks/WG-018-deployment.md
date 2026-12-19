# WG-018 — systemd, Docker and release packaging

Priority: P2 · Status: done · Depends on WG-001, WG-016.

## Scope

Implement systemd service, Docker container, and release packaging for deployment.

## Work

- systemd user service unit file.
- Dockerfile for container deployment.
- docker-compose.yml for local development.
- Release packaging for multiple platforms (Linux, macOS).
- Reproducible builds with pinned toolchain.

## Acceptance

- systemd service starts WebGate on boot.
- Docker container runs WebGate with configurable environment.
- Release binaries are available for multiple platforms.
- Builds are reproducible with pinned toolchain.
- Tests verify deployment configurations.

## Implementation

- `deploy/systemd/webgate.service`: systemd user service.
- `deploy/Dockerfile`: container image.
- `deploy/docker-compose.yml`: local development setup.
- `.github/workflows/release.yml`: multi-platform release builds.
- `rust-toolchain.toml`: pinned toolchain for reproducible builds.