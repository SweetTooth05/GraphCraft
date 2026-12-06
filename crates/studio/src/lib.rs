//! GraphCraft Studio: a local, self-hosted Fabric-shape workspace.
//!
//! One process owns a real Delta lakehouse, durable event streams, inspectable
//! pipelines, a Power BI-style report and a bring-your-own-model agent. The
//! desktop GPUI app stays the report authoring surface; Studio is the workspace
//! and the HTTP surface.

pub mod http;
pub mod platform;
pub mod router;
pub mod seed;
pub mod state;
pub mod tools;
pub mod web;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

pub use state::Studio;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::SeqCst)
}

pub struct ServeOptions {
    pub root: PathBuf,
    pub host: String,
    pub port: u16,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions {
            root: PathBuf::from("graphcraft-workspace"),
            host: "127.0.0.1".into(),
            port: 8790,
        }
    }
}

/// Open the platform (seeding the default workspace on first run) and serve.
pub fn serve(options: ServeOptions) -> Result<(), String> {
    let platform = platform::Platform::open(&options.root)?;
    http::serve(platform, &options.host, options.port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_increase() {
        let a = next_id();
        let b = next_id();
        assert!(b > a);
    }

    #[test]
    fn studio_seeds_a_working_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let studio = Studio::open(dir.path()).unwrap();
        assert!(studio.lake.table_exists("sales", "sales"));
        assert!(
            dir.path()
                .join("warehouse")
                .join("sales")
                .join("sales")
                .join("_delta_log")
                .exists()
        );
        assert!(studio.lake.table_exists("sales", "daily_revenue"));
        assert!(!studio.pipelines.list().unwrap().is_empty());
        assert!(dir.path().join("streams").join("live_orders").exists());
        assert!(
            studio
                .lake
                .read_limit("sales", "daily_revenue", 5)
                .unwrap()
                .rows
                .len()
                > 0
        );
    }
}
