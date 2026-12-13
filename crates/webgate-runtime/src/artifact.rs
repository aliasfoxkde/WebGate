//! Artifact storage for browser-produced files (screenshots, PDFs, downloads).

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::RwLock;
use uuid::Uuid;
use webgate_core::{Id, WebGateError};

/// Metadata for a stored artifact.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ArtifactMeta {
    pub artifact_id: Id,
    pub job_id: Option<Id>,
    pub kind: ArtifactKind,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub created_at: String,
}

/// Kind of artifact.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Screenshot,
    Pdf,
    Download,
    Other,
}

/// File-backed artifact store.
#[derive(Clone)]
pub struct ArtifactStore {
    base_dir: PathBuf,
    index: Arc<RwLock<std::collections::HashMap<Id, ArtifactMeta>>>,
}

impl ArtifactStore {
    pub fn new(base_dir: PathBuf) -> Self {
        // Ensure the base directory exists.
        let _ = std::fs::create_dir_all(&base_dir);
        Self {
            base_dir,
            index: Arc::new(RwLock::new(std::collections::HashMap::new())),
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
        let artifact_id = Uuid::new_v4();
        let size_bytes = data.len() as u64;
        let created_at = chrono::Utc::now().to_rfc3339();

        // Write the file.
        let artifact_path = self.base_dir.join(artifact_id.to_string());
        tokio::fs::write(&artifact_path, &data)
            .await
            .map_err(|e| WebGateError::Upstream(format!("artifact write failed: {e}")))?;

        let meta = ArtifactMeta {
            artifact_id: artifact_id.clone(),
            job_id,
            kind,
            filename: filename.to_string(),
            content_type: content_type.to_string(),
            size_bytes,
            created_at,
        };

        // Update the index.
        self.index.write().await.insert(artifact_id, meta.clone());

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
}
