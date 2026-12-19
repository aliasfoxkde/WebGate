//! Evidence normalization: canonical URLs and content hashing.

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

}
