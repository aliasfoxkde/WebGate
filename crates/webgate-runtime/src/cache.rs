//! Small TTL cache for idempotent retrieval results (fetch/research).
//!
//! Only successful, idempotent reads are cached; failures and policy denials
//! are never stored. Entries expire after `ttl` and the cache is bounded by
//! `max_entries` (oldest entries evicted first).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::RwLock;

#[derive(Clone)]
pub struct TtlCache {
    ttl: Duration,
    max_entries: usize,
    entries: Arc<RwLock<HashMap<String, (Instant, String)>>>,
}

impl TtlCache {
    pub fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries,
            entries: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// A cache with zero TTL is disabled: `get` always misses.
    pub fn disabled() -> Self {
        Self::new(Duration::ZERO, 0)
    }

    pub fn get(&self, key: &str) -> Option<String> {
        if self.ttl.is_zero() {
            return None;
        }
        let entries = self.entries.read();
        let (stored, value) = entries.get(key)?;
        if stored.elapsed() >= self.ttl {
            return None;
        }
        Some(value.clone())
    }

    pub fn insert(&self, key: String, value: String) {
        if self.ttl.is_zero() || self.max_entries == 0 {
            return;
        }
        let mut entries = self.entries.write();
        if entries.len() >= self.max_entries {
            // Evict the oldest entry.
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, (stored, _))| *stored)
                .map(|(k, _)| k.clone())
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(key, (Instant::now(), value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_misses_when_disabled() {
        let cache = TtlCache::disabled();
        cache.insert("k".into(), "v".into());
        assert!(cache.get("k").is_none());
    }

    #[test]
    fn hit_within_ttl() {
        let cache = TtlCache::new(Duration::from_secs(60), 4);
        cache.insert("k".into(), "v".into());
        assert_eq!(cache.get("k").as_deref(), Some("v"));
    }

    #[test]
    fn bounded_eviction() {
        let cache = TtlCache::new(Duration::from_secs(60), 2);
        cache.insert("a".into(), "1".into());
        cache.insert("b".into(), "2".into());
        cache.insert("c".into(), "3".into());
        assert!(cache.get("a").is_none());
        assert_eq!(cache.get("b").as_deref(), Some("2"));
        assert_eq!(cache.get("c").as_deref(), Some("3"));
    }
}
