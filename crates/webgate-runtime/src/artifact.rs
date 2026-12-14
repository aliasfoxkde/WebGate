//! Artifact storage for browser-produced files (screenshots, PDFs, downloads,
//! generated images).
//!
//! Uploads are validated before they touch disk: filenames must be safe
//! basenames (no traversal), payloads are capped, and every stored artifact
//! carries a SHA-256 for integrity. Retention bounds age and total size.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::RwLock;
use uuid::Uuid;
use webgate_core::{Id, WebGateError};

/// Default retention: 7 days, 1 GiB total.
pub const DEFAULT_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub const DEFAULT_MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// Metadata for a stored artifact.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ArtifactMeta {
    pub artifact_id: Id,
    pub job_id: Option<Id>,
    pub kind: ArtifactKind,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub created_at: String,
}

/// Kind of artifact.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Screenshot,
    Pdf,
    Image,
    Download,
    Other,
}

impl ArtifactKind {
    /// Map a content type onto an artifact kind.
    pub fn from_content_type(content_type: &str) -> Self {
        match content_type {
            "image/png" | "image/jpeg" | "image/webp" | "image/gif" => Self::Image,
            "application/pdf" => Self::Pdf,
            _ => Self::Other,
        }
    }
}

/// File-backed artifact store with validation and retention.
#[derive(Clone)]
pub struct ArtifactStore {
    base_dir: PathBuf,
    index: Arc<RwLock<std::collections::HashMap<Id, ArtifactMeta>>>,
    max_age: Duration,
    max_bytes: u64,
}

impl ArtifactStore {
    pub fn new(base_dir: PathBuf) -> Self {
        Self::with_retention(base_dir, DEFAULT_MAX_AGE, DEFAULT_MAX_BYTES)
    }

    pub fn with_retention(base_dir: PathBuf, max_age: Duration, max_bytes: u64) -> Self {
        // Ensure the base directory exists.
        let _ = std::fs::create_dir_all(&base_dir);
        Self {
            base_dir,
            index: Arc::new(RwLock::new(std::collections::HashMap::new())),
            max_age,
            max_bytes,
        }
    }

    /// Store an artifact from raw bytes. Returns the artifact metadata.
    pub async fn store(
        &self,
        job_id: Option<Id>,
        kind: ArtifactKind,
        filename: &str,
        content_type: &str,
        data: Vec<u8>,
    ) -> Result<ArtifactMeta, WebGateError> {
        validate_filename(filename)?;
        if data.len() as u64 > self.max_bytes {
            return Err(WebGateError::InvalidRequest(format!(
                "artifact exceeds max size of {} bytes",
                self.max_bytes
            )));
        }
        let artifact_id = Uuid::new_v4();
        let size_bytes = data.len() as u64;
        let sha256 = webgate_core::evidence::content_hash(&data);
        let created_at = chrono::Utc::now().to_rfc3339();

        // Write the file.
        let artifact_path = self.base_dir.join(artifact_id.to_string());
        tokio::fs::write(&artifact_path, &data)
            .await
            .map_err(|e| WebGateError::Upstream(format!("artifact write failed: {e}")))?;

        let meta = ArtifactMeta {
            artifact_id,
            job_id,
            kind,
            filename: filename.to_string(),
            content_type: content_type.to_string(),
            size_bytes,
            sha256,
            created_at,
        };

        // Update the index, then enforce retention.
        self.index.write().await.insert(artifact_id, meta.clone());
        self.prune().await;

        Ok(meta)
    }

    /// Retrieve an artifact by ID. Returns the raw bytes.
    pub async fn retrieve(&self, artifact_id: Uuid) -> Result<Vec<u8>, WebGateError> {
        let path = self.base_dir.join(artifact_id.to_string());
        tokio::fs::read(&path)
            .await
            .map_err(|_| WebGateError::InvalidRequest(format!("artifact not found: {artifact_id}")))
    }

    /// Get artifact metadata by ID.
    pub async fn meta(&self, artifact_id: Uuid) -> Option<ArtifactMeta> {
        self.index.read().await.get(&artifact_id).cloned()
    }

    /// List all artifacts, optionally filtered by job ID.
    pub async fn list(&self, job_id: Option<Uuid>) -> Vec<ArtifactMeta> {
        let index = self.index.read().await;
        index
            .values()
            .filter(|m| match job_id {
                Some(jid) => m.job_id == Some(jid),
                None => true,
            })
            .cloned()
            .collect()
    }

    /// Delete an artifact by ID.
    pub async fn delete(&self, artifact_id: Uuid) -> Result<(), WebGateError> {
        let path = self.base_dir.join(artifact_id.to_string());
        tokio::fs::remove_file(&path).await.map_err(|_| {
            WebGateError::InvalidRequest(format!("artifact not found: {artifact_id}"))
        })?;
        self.index.write().await.remove(&artifact_id);
        Ok(())
    }

    /// Enforce retention: drop artifacts older than `max_age`, then drop the
    /// oldest until total size fits `max_bytes`.
    pub async fn prune(&self) {
        let now = chrono::Utc::now();
        let mut index = self.index.write().await;
        index.retain(|id, meta| {
            let expired = chrono::DateTime::parse_from_rfc3339(&meta.created_at)
                .map(|ts| {
                    (now - ts.with_timezone(&chrono::Utc))
                        >= chrono::Duration::from_std(self.max_age)
                            .unwrap_or(chrono::Duration::zero())
                })
                .unwrap_or(true);
            if expired {
                let _ = std::fs::remove_file(self.base_dir.join(id.to_string()));
            }
            !expired
        });
        let mut total: u64 = index.values().map(|m| m.size_bytes).sum();
        if total > self.max_bytes {
            let mut ordered: Vec<(Id, u64)> =
                index.iter().map(|(id, m)| (*id, m.size_bytes)).collect();
            ordered.sort_by_key(|(id, _)| {
                index
                    .get(id)
                    .and_then(|m| chrono::DateTime::parse_from_rfc3339(&m.created_at).ok())
                    .map(|ts| ts.with_timezone(&chrono::Utc))
                    .unwrap_or_else(chrono::Utc::now)
            });
            for (id, size) in ordered {
                if total <= self.max_bytes {
                    break;
                }
                index.remove(&id);
                let _ = std::fs::remove_file(self.base_dir.join(id.to_string()));
                total = total.saturating_sub(size);
            }
        }
    }
}

/// Reject filenames that could escape the artifact directory or confuse logs.
fn validate_filename(filename: &str) -> Result<(), WebGateError> {
    if filename.is_empty() || filename.len() > 255 {
        return Err(WebGateError::InvalidRequest(
            "artifact filename must be 1-255 bytes".to_string(),
        ));
    }
    if filename == "." || filename == ".." || filename.contains('/') || filename.contains('\\') {
        return Err(WebGateError::InvalidRequest(
            "artifact filename must be a plain basename".to_string(),
        ));
    }
    if filename.chars().any(|c| c.is_control()) {
        return Err(WebGateError::InvalidRequest(
            "artifact filename contains control characters".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (ArtifactStore, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (ArtifactStore::new(dir.path().to_path_buf()), dir)
    }

    #[tokio::test]
    async fn store_rejects_traversal_and_oversize() {
        let dir = tempfile::tempdir().unwrap();
        let store = ArtifactStore::with_retention(
            dir.path().to_path_buf(),
            DEFAULT_MAX_AGE,
            4, // bytes
        );
        let err = store
            .store(
                None,
                ArtifactKind::Image,
                "../escape.png",
                "image/png",
                vec![0],
            )
            .await
            .unwrap_err();
        assert!(matches!(err, WebGateError::InvalidRequest(_)));
        let err = store
            .store(None, ArtifactKind::Image, "a.png", "image/png", vec![0; 10])
            .await
            .unwrap_err();
        assert!(matches!(err, WebGateError::InvalidRequest(_)));
    }

    #[tokio::test]
    async fn store_hashes_and_roundtrips() {
        let (store, _dir) = store();
        let meta = store
            .store(
                None,
                ArtifactKind::Image,
                "a.png",
                "image/png",
                b"abc".to_vec(),
            )
            .await
            .unwrap();
        assert_eq!(
            meta.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let bytes = store.retrieve(meta.artifact_id).await.unwrap();
        assert_eq!(bytes, b"abc");
        assert_eq!(store.list(None).await.len(), 1);
    }

    #[tokio::test]
    async fn retention_prunes_expired() {
        let dir = tempfile::tempdir().unwrap();
        let store = ArtifactStore::with_retention(
            dir.path().to_path_buf(),
            Duration::ZERO,
            DEFAULT_MAX_BYTES,
        );
        store
            .store(None, ArtifactKind::Image, "a.png", "image/png", vec![0])
            .await
            .unwrap();
        assert!(store.list(None).await.is_empty());
    }

    #[tokio::test]
    async fn retention_prunes_oversize() {
        let dir = tempfile::tempdir().unwrap();
        let store = ArtifactStore::with_retention(
            dir.path().to_path_buf(),
            DEFAULT_MAX_AGE,
            4, // bytes
        );
        store
            .store(None, ArtifactKind::Image, "a.png", "image/png", vec![0; 3])
            .await
            .unwrap();
        store
            .store(None, ArtifactKind::Image, "b.png", "image/png", vec![0; 3])
            .await
            .unwrap();
        assert_eq!(store.list(None).await.len(), 1);
    }
}
