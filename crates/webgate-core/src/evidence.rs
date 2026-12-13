//! Evidence normalization: canonical URLs, content hashing, deduplication, and citations.

use crate::{Citation, Evidence};
use sha2::{Digest, Sha256};
use url::Url;

/// Canonicalize a URL for deduplication and stable comparison.
///
/// Lowercases scheme/host (via [`Url`]), drops the fragment, and strips default
/// ports. Returns `None` for unparseable or non-http(s) URLs.
pub fn canonicalize_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw.trim()).ok()?;
    match url.scheme() {
        "http" | "https" => {}
        _ => return None,
    }
    url.set_fragment(None);
    let default_port = if url.scheme() == "http" {
        Some(80)
    } else {
        Some(443)
    };
    if url.port() == default_port {
        let _ = url.set_port(None);
    }
    Some(url.to_string())
}

/// SHA-256 hex digest of raw bytes, used for evidence content hashing.
pub fn content_hash(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Normalize an evidence record in place: canonical URL, content hash from
/// markdown when missing, and trimmed retrieval timestamp.
pub fn normalize_evidence(record: &mut Evidence) {
    if let Some(canonical) = canonicalize_url(&record.canonical_url) {
        record.canonical_url = canonical;
    }
    if record.content_hash.is_none() {
        if let Some(markdown) = record.markdown.as_deref() {
            record.content_hash = Some(content_hash(markdown.as_bytes()));
        }
    }
    record.retrieved_at = record.retrieved_at.trim().to_string();
}

/// Deduplicate evidence, preferring content hash and falling back to canonical URL.
///
/// Preserves input order; the first occurrence of each key wins.
pub fn dedupe_evidence(records: Vec<Evidence>) -> Vec<Evidence> {
    let mut seen_hashes = std::collections::HashSet::new();
    let mut seen_urls = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(records.len());
    for mut record in records {
        normalize_evidence(&mut record);
        let duplicate = match record.content_hash.clone() {
            Some(hash) => !seen_hashes.insert(hash),
            None => !seen_urls.insert(record.canonical_url.clone()),
        };
        if !duplicate {
            out.push(record);
        }
    }
    out
}

/// Extract markdown links `[title](url)` as citations, resolving relative URLs
/// against `base_url` when provided.
pub fn extract_citations(markdown: &str, base_url: Option<&Url>) -> Vec<Citation> {
    let mut citations = Vec::new();
    let bytes = markdown.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        let Some(relative_title_end) = markdown[i + 1..].find(']') else {
            break;
        };
        let title_end = i + 1 + relative_title_end;
        let title = &markdown[i + 1..title_end];
        let after_title = title_end + 1;
        if after_title >= bytes.len() || bytes[after_title] != b'(' {
            i = after_title;
            continue;
        }
        let Some(relative_url_end) = find_closing_paren(markdown, after_title + 1) else {
            break;
        };
        let url_end = after_title + 1 + relative_url_end;
        let inner = &markdown[after_title + 1..url_end];
        let (raw_url, link_title) = split_url_title(inner);
        if !raw_url.is_empty() {
            let resolved = resolve_url(&raw_url, base_url);
            citations.push(Citation {
                citation_id: uuid::Uuid::new_v4(),
                url: resolved,
                title: if title.trim().is_empty() {
                    link_title
                } else {
                    Some(title.trim().to_string())
                },
                snippet: None,
                locator: None,
            });
        }
        i = url_end + 1;
    }
    citations
}

fn find_closing_paren(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                if depth == 0 {
                    return Some(i - start);
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn split_url_title(inner: &str) -> (String, Option<String>) {
    let trimmed = inner.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let url = parts.next().unwrap_or("").trim().to_string();
    let title = parts
        .next()
        .map(|t| t.trim().trim_matches('"').to_string())
        .filter(|t| !t.is_empty());
    (url, title)
}

fn resolve_url(raw: &str, base: Option<&Url>) -> String {
    match base {
        Some(base) => match base.join(raw) {
            Ok(resolved) => resolved.to_string(),
            Err(_) => raw.to_string(),
        },
        None => raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalize_url_normalizes_and_rejects() {
        assert_eq!(
            canonicalize_url("HTTPS://Example.COM:443/path#frag"),
            Some("https://example.com/path".to_string())
        );
        assert_eq!(
            canonicalize_url("http://example.com:80/"),
            Some("http://example.com/".to_string())
        );
        assert_eq!(canonicalize_url("ftp://example.com"), None);
        assert_eq!(canonicalize_url("not a url"), None);
    }

    #[test]
    fn content_hash_is_stable() {
        assert_eq!(content_hash(b"abc"), content_hash(b"abc"));
        assert_ne!(content_hash(b"abc"), content_hash(b"abd"));
        assert_eq!(
            content_hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn dedupe_prefers_hash_then_url() {
        let a = sample_evidence("https://example.com/a", Some("hash-1"));
        let mut b = sample_evidence("https://example.com/a", Some("hash-1"));
        let c = sample_evidence("https://example.com/a", None);
        b.canonical_url = "https://example.com/b".to_string();
        let deduped = dedupe_evidence(vec![a.clone(), b.clone(), c]);
        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].canonical_url, "https://example.com/a");
    }

    #[test]
    fn extract_citations_resolves_relative() {
        let base = Url::parse("https://example.com/docs/").unwrap();
        let markdown = "See [Example](../page) and [Abs](https://other.com/x).";
        let citations = extract_citations(markdown, Some(&base));
        assert_eq!(citations.len(), 2);
        assert_eq!(citations[0].url, "https://example.com/page");
        assert_eq!(citations[0].title.as_deref(), Some("Example"));
        assert_eq!(citations[1].url, "https://other.com/x");
    }

    fn sample_evidence(url: &str, hash: Option<&str>) -> Evidence {
        Evidence {
            evidence_id: uuid::Uuid::new_v4(),
            source_id: "src".to_string(),
            connector_id: "conn".to_string(),
            canonical_url: url.to_string(),
            title: None,
            author: None,
            published_at: None,
            retrieved_at: " 2026-01-01T00:00:00Z ".to_string(),
            content_type: None,
            markdown: None,
            content_hash: hash.map(|h| h.to_string()),
            citations: vec![],
            metadata: serde_json::json!({}),
        }
    }
}
