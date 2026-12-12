//! Operation-level audit records and log redaction helpers.
//!
//! `docs/security.md` requires every operation to carry a request/job ID and
//! to record the backend ID, operation type, timestamp, outcome class, and
//! policy decision. Secrets and raw content must never reach logs.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Outcome classification for an audited operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeClass {
    /// The operation completed successfully.
    Success,
    /// The operation was rejected by policy before any side effect.
    PolicyDenied,
    /// The operation failed with an error.
    Failure,
    /// Remote submission/completion is ambiguous; never auto-replayed.
    CompletionUnknown,
}

/// One audited operation record.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditEntry {
    pub request_id: String,
    pub operation: String,
    pub backend_id: Option<String>,
    pub timestamp_unix_secs: u64,
    pub outcome: OutcomeClass,
    pub policy_decision: String,
}

impl AuditEntry {
    pub fn new(request_id: impl Into<String>, operation: impl Into<String>) -> Self {
        Self {
            request_id: request_id.into(),
            operation: operation.into(),
            backend_id: None,
            timestamp_unix_secs: now_unix_secs(),
            outcome: OutcomeClass::Success,
            policy_decision: "allow".to_string(),
        }
    }

    pub fn with_backend(mut self, backend_id: impl Into<String>) -> Self {
        self.backend_id = Some(backend_id.into());
        self
    }

    pub fn with_outcome(mut self, outcome: OutcomeClass) -> Self {
        self.outcome = outcome;
        self
    }

    pub fn with_policy(mut self, policy_decision: impl Into<String>) -> Self {
        self.policy_decision = policy_decision.into();
        self
    }
}

/// A bounded, in-process audit sink. Oldest entries are dropped when full.
#[derive(Clone, Default)]
pub struct AuditLog {
    entries: Arc<Mutex<VecDeque<AuditEntry>>>,
    capacity: usize,
}

impl AuditLog {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Arc::new(Mutex::new(VecDeque::with_capacity(capacity.min(1024)))),
            capacity: capacity.max(1),
        }
    }

    pub fn record(&self, entry: AuditEntry) {
        let mut entries = self.entries.lock().expect("audit log poisoned");
        if entries.len() == self.capacity {
            entries.pop_front();
        }
        entries.push_back(entry);
    }

    pub fn entries(&self) -> Vec<AuditEntry> {
        self.entries
            .lock()
            .expect("audit log poisoned")
            .iter()
            .cloned()
            .collect()
    }
}

/// Replace a secret value with a fixed placeholder so it never reaches logs.
pub fn redact_secret(secret: &str) -> String {
    if secret.is_empty() {
        "<empty>".to_string()
    } else {
        "<redacted>".to_string()
    }
}

/// Strip query and fragment from a URL for safe logging. Query strings and
/// fragments commonly carry tokens or session identifiers.
pub fn redact_url(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) => {
            parsed.set_query(None);
            parsed.set_fragment(None);
            parsed.to_string()
        }
        Err(_) => "<unparseable-url>".to_string(),
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_entry_defaults_to_allow_and_success() {
        let entry = AuditEntry::new("req-1", "research");
        assert_eq!(entry.request_id, "req-1");
        assert_eq!(entry.operation, "research");
        assert_eq!(entry.outcome, OutcomeClass::Success);
        assert_eq!(entry.policy_decision, "allow");
        assert!(entry.backend_id.is_none());
    }

    #[test]
    fn audit_log_is_bounded_and_drops_oldest() {
        let log = AuditLog::new(2);
        log.record(AuditEntry::new("a", "op"));
        log.record(AuditEntry::new("b", "op"));
        log.record(AuditEntry::new("c", "op"));
        let entries = log.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].request_id, "b");
        assert_eq!(entries[1].request_id, "c");
    }

    #[test]
    fn audit_log_is_shared_across_clones() {
        let log = AuditLog::new(8);
        let clone = log.clone();
        clone.record(AuditEntry::new("x", "op"));
        assert_eq!(log.entries().len(), 1);
    }

    #[test]
    fn outcome_classes_serialize_snake_case() {
        let json = serde_json::to_string(&OutcomeClass::CompletionUnknown).unwrap();
        assert_eq!(json, "\"completion_unknown\"");
    }

    #[test]
    fn redact_secret_never_returns_the_secret() {
        assert_eq!(redact_secret("hunter2"), "<redacted>");
        assert_eq!(redact_secret(""), "<empty>");
    }

    #[test]
    fn redact_url_strips_query_and_fragment() {
        assert_eq!(
            redact_url("https://example.com/a/b?token=secret#frag"),
            "https://example.com/a/b"
        );
        assert_eq!(redact_url("not a url"), "<unparseable-url>");
    }
}
