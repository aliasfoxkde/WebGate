# WG-016 — Auth, SSRF, audit, retention and deployment hardening

Priority: P1 · Status: done · Depends on WG-008, WG-014.

## Scope

Implement authentication, SSRF protection, audit logging, retention controls, and deployment hardening.

## Work

- Bearer token authentication for API endpoints.
- SSRF protection: validate egress URLs, reject private/link-local/metadata IPs.
- Audit logging with redacted secrets and URLs.
- Token scopes for read/write operations.
- Artifact retention controls.
- systemd and Docker deployment examples.

## Acceptance

- API endpoints require bearer token when configured.
- SSRF validation rejects private, link-local, and metadata IPs.
- Audit log records operations with redacted secrets.
- Token scopes enforce read/write permissions.
- Deployment examples work for systemd and Docker.
- Tests cover auth, SSRF, audit, and scopes.

## Implementation

- `crates/webgate-core/src/policy.rs`: validate_egress_url, SSRF checks.
- `crates/webgate-core/src/audit.rs`: AuditEntry, AuditLog, redact_secret, redact_url.
- `crates/webgate-api/src/lib.rs`: ensure_authorized, ensure_authorized_scope.
- `deploy/systemd/webgate.service`, `deploy/Dockerfile`, `deploy/docker-compose.yml`.
- Tests cover auth, SSRF, audit, and scopes.