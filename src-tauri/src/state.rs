use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub work_dir: String,
    pub message_delay_min_ms: u64,
    pub message_delay_max_ms: u64,
    pub rate_limit_per_min: u32,
    pub session_cap: u32,
    pub log_max_entries: usize,
}

impl Default for AppConfig {
    fn default() -> Self {
        let wd = std::env::current_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| ".".to_string());
        Self {
            work_dir: wd,
            message_delay_min_ms: 15_000,
            message_delay_max_ms: 30_000,
            rate_limit_per_min: 10,
            session_cap: 200,
            log_max_entries: 500,
        }
    }
}

pub struct AppState {
    pub config: RwLock<AppConfig>,
    pub tool_calls: RwLock<u32>,
    pub session_tool_calls: RwLock<u32>,
    pub paused: RwLock<bool>,
}

impl AppState {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            config: RwLock::new(AppConfig::default()),
            tool_calls: RwLock::new(0),
            session_tool_calls: RwLock::new(0),
            paused: RwLock::new(false),
        })
    }

    pub async fn work_dir(&self) -> String {
        self.config.read().await.work_dir.clone()
    }
}
