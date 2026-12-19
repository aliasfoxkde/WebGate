# WG-012 — GitHub and RSS connectors

Priority: P1 · Status: done · Depends on WG-011.

## Scope

Implement GitHub API connector and RSS/Atom feed connector for source retrieval.

## Work

- GitHub connector: search repositories, fetch repository details via GitHub API.
- RSS connector: fetch and parse RSS/Atom feeds, extract items as evidence records.
- Both connectors normalize results into EvidenceRecord with canonical URLs and content hashes.
- Fake HTTP client for deterministic testing.

## Acceptance

- GitHub connector searches repositories and fetches details via authorized API.
- RSS connector fetches feeds and parses items into evidence records.
- Both connectors handle errors gracefully and surface API errors.
- Tests cover search, fetch, error handling, and normalization.

## Implementation

- `crates/webgate-connectors/src/github.rs`: GitHubConnector, GitHubConfig.
- `crates/webgate-connectors/src/rss.rs`: RssConnector, RssConfig.
- `crates/webgate-connectors/src/http.rs`: HttpClient trait, ReqwestClient.
- Tests use FakeHttp for deterministic testing.