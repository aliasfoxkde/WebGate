//! Shared execution runtime. HTTP, CLI, and MCP facades must call this layer.

use std::sync::Arc;
use tokio::sync::Semaphore;

#[derive(Clone)]
pub struct RuntimeLimits {
    pub max_chat_requests: Arc<Semaphore>,
    pub max_research_jobs: Arc<Semaphore>,
    pub max_browser_sessions: Arc<Semaphore>,
}

impl RuntimeLimits {
    pub fn new(max_chat: usize, max_research: usize, max_browser: usize) -> Self {
        Self {
            max_chat_requests: Arc::new(Semaphore::new(max_chat)),
            max_research_jobs: Arc::new(Semaphore::new(max_research)),
            max_browser_sessions: Arc::new(Semaphore::new(max_browser)),
        }
    }
}
