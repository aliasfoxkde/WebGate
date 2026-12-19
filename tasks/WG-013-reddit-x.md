# WG-013 — Reddit and X authorized API connectors

Priority: P2 · Status: done · Depends on WG-011.

## Scope

Implement Reddit and X (Twitter) connectors using authorized APIs.

## Work

- Reddit connector: search posts, fetch thread details via Reddit JSON API.
- X connector: search tweets via X API v2 with bearer token authentication.
- Both connectors normalize results into EvidenceRecord with canonical URLs and content hashes.
- Respect API rate limits and terms of service.

## Acceptance

- Reddit connector searches posts and fetches threads via authorized API.
- X connector searches tweets via operator-authorized API with bearer token.
- Both connectors handle errors gracefully and surface API errors.
- Tests cover search, fetch, error handling, and normalization.

## Implementation

- `crates/webgate-connectors/src/reddit.rs`: RedditConnector, RedditConfig.
- `crates/webgate-connectors/src/x.rs`: XConnector, XConfig.
- Tests use FakeHttp for deterministic testing.