# WG-011 — Normalized evidence and citation model

Priority: P1 · Status: done · Depends on WG-002.

## Scope

Implement canonical evidence model with citation IDs, source timestamps, deduplication, and content hashing.

## Work

- Evidence record type with canonical URL, content hash, citations, and metadata.
- URL canonicalization (lowercase scheme/host, drop fragment, strip default ports).
- SHA-256 content hashing for deduplication.
- Citation extraction from markdown links.
- Deduplication preferring content hash, falling back to canonical URL.

## Acceptance

- Evidence records retain source URL/ID, retrieval and publication timestamps, hashes, citations, and metadata.
- Canonicalization produces stable URLs for deduplication.
- Content hashing enables deduplication by content.
- Citation extraction resolves relative URLs.
- Tests cover canonicalization, hashing, deduplication, and citation extraction.

## Implementation

- `crates/webgate-core/src/evidence.rs`: canonicalize_url, content_hash, normalize_evidence, dedupe_evidence, extract_citations.
- `crates/webgate-connectors/src/lib.rs`: EvidenceRecord type.
- `crates/webgate-runtime/src/orchestrator.rs`: normalize_record, page_to_record.
- Tests cover evidence normalization and deduplication.