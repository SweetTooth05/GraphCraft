//! Append-only audit trail. One JSONL file per workspace, plus a platform file.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditEvent {
    pub at: i64,
    pub actor: String,
    #[serde(default)]
    pub email: String,
    pub workspace: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub status: u16,
    #[serde(default)]
    pub action: String,
}

pub struct AuditLog {
    root: PathBuf,
    lock: Mutex<()>,
}

impl AuditLog {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, String> {
        let root = root.into();
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        Ok(AuditLog {
            root,
            lock: Mutex::new(()),
        })
    }

    pub fn append(&self, event: &AuditEvent) -> Result<(), String> {
        let _guard = self.lock.lock().map_err(|_| "audit lock".to_string())?;
        let path = self.file(&event.workspace);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        let line = serde_json::to_string(event).map_err(|e| e.to_string())?;
        writeln!(file, "{line}").map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list(&self, workspace: &str, limit: usize) -> Vec<AuditEvent> {
        let path = self.file(workspace);
        let Ok(text) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        let mut events: Vec<AuditEvent> = text
            .lines()
            .rev()
            .take(limit)
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        events.reverse();
        events
    }

    fn file(&self, workspace: &str) -> PathBuf {
        if workspace == "platform" || workspace == "-" {
            self.root.join("audit-platform.jsonl")
        } else {
            self.root
                .join("workspaces")
                .join(safe(workspace))
                .join("audit.jsonl")
        }
    }
}

fn safe(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn log(
    log: &AuditLog,
    workspace: &str,
    actor: &str,
    email: &str,
    method: &str,
    path: &str,
    status: u16,
    action: &str,
) {
    let event = AuditEvent {
        at: crate::now_ms(),
        actor: actor.into(),
        email: email.into(),
        workspace: workspace.into(),
        method: method.into(),
        path: path.into(),
        status,
        action: action.into(),
    };
    let _ = log.append(&event);
}

pub fn ensure_dir(path: &Path) {
    let _ = std::fs::create_dir_all(path);
}
