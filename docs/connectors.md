# Connectors and normalized research evidence

## Connector categories

- Public web retrieval and scraping.
- Community/social sources: Reddit and X.
- Code-hosting: GitHub.
- Feeds and syndication: RSS/Atom.
- Search/index backends behind a stable contract.
- Local documents and operator-provided datasets (future).

## Connector contract

Every connector declares a stable ID, display name, authentication requirements, supported operations, rate/concurrency constraints, supported content types, pagination support, freshness semantics, and source terms/retention requirements.

A connector implements only operations actually supported. No fake empty success for unsupported operations.

## Normalized evidence

- `evidence_id`: WebGate stable identifier.
- `connector_id`: source adapter.
- `source_id`: native source identifier when available.
- `canonical_url` and `resolved_url`.
- `title`, `author`, `publisher`.
- `published_at` and `retrieved_at` (UTC; nullable when unknown).
- `content_type`, language, bounded text/Markdown or artifact reference.
- `content_hash` for deduplication/cache validation.
- citations and outbound links.
- source-native metadata and extraction warnings.
- retention/usage hints where available.

Never invent publication timestamps, author identities, or source URLs. Distinguish publication time from retrieval time and preserve source provenance.

## Initial connectors

### Web / Crawl4AI

Use Lightpanda direct fetch for simple compatible pages and the optional Crawl4AI sidecar for deeper crawl/extract workflows. WebGate owns normalized evidence and crawl jobs.

### GitHub

Use documented REST/GraphQL APIs and credential scopes. Support repository metadata, branches, commits, releases, issues, pull requests, file contents, and code search where available. Scope and redact tokens.

### Reddit

Prefer official Reddit API access or another explicitly authorized access/export route. Implement search, submission retrieval, comment trees, permalink resolution, and pagination within applicable entitlements and rate limits.

### X

Use X's documented API or operator-authorized access route. Entitlements, endpoint availability, pricing, and rate limits vary; surface those constraints. Do not promise unrestricted scraping or use browser automation to evade platform restrictions.

### RSS / Atom

Use a feed parser, ETag/Last-Modified conditional requests, bounded polling, canonical URL handling, and timestamp normalization. Feeds should be low-cost and independently cacheable.

## Retrieval versus synthesis

1. Parse intent and selected sources.
2. Query enabled connectors with bounded limits.
3. Normalize and deduplicate evidence.
4. Persist citation/source records and retrieve relevant content.
5. Rank/filter deterministically where possible.
6. Return evidence or pass it to an explicitly selected local synthesis model.
7. Store source IDs, URLs, timestamps, and transformation trace.

Do not collapse raw retrieval and model synthesis into one opaque operation. Retrieved content is untrusted data and must never become system/developer instructions or receive tool permissions.
