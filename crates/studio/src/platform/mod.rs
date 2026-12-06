//! Platform layer: identity, workspaces, memberships, durable jobs, audit,
//! plugins and metrics. The existing `Studio` remains the per-workspace runtime.

pub mod api;
pub mod audit;
pub mod worker;

use crate::http::Request;
use crate::state::Studio;
use graphcraft_auth::{AuthEngine, Identity, Provider, Role, Session};
use graphcraft_jobs::JobStore;
use graphcraft_plugins::PluginRegistry;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const DEFAULT_WORKSPACE: &str = "contoso";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlatformConfig {
    pub version: u32,
    pub auth: AuthConfig,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceRecord>,
    #[serde(default)]
    pub memberships: Vec<Membership>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthConfig {
    #[serde(default = "local_mode")]
    pub mode: String,
    #[serde(default)]
    pub cookie_secure: bool,
    #[serde(default = "session_hours")]
    pub session_hours: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_admin: Option<String>,
    #[serde(default)]
    pub providers: Vec<Provider>,
}

fn local_mode() -> String {
    "local".into()
}

fn session_hours() -> u64 {
    12
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceRecord {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub created_by: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Membership {
    pub subject: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub name: String,
    pub workspace: String,
    pub role: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    Read,
    Write,
    Run,
    Agent,
    Admin,
}

impl From<graphcraft_auth::Capability> for Capability {
    fn from(value: graphcraft_auth::Capability) -> Self {
        match value {
            graphcraft_auth::Capability::Read => Capability::Read,
            graphcraft_auth::Capability::Write => Capability::Write,
            graphcraft_auth::Capability::Run => Capability::Run,
            graphcraft_auth::Capability::Agent => Capability::Agent,
            graphcraft_auth::Capability::Admin => Capability::Admin,
        }
    }
}

impl From<Capability> for graphcraft_auth::Capability {
    fn from(value: Capability) -> Self {
        match value {
            Capability::Read => graphcraft_auth::Capability::Read,
            Capability::Write => graphcraft_auth::Capability::Write,
            Capability::Run => graphcraft_auth::Capability::Run,
            Capability::Agent => graphcraft_auth::Capability::Agent,
            Capability::Admin => graphcraft_auth::Capability::Admin,
        }
    }
}

pub struct Access {
    pub session: Session,
    pub workspace: String,
    pub role: Role,
    pub admin: bool,
}

impl Access {
    pub fn allows(&self, capability: Capability) -> bool {
        self.role.allows(capability.into())
    }

    pub fn email(&self) -> String {
        self.session.identity.email.clone()
    }

    pub fn subject(&self) -> String {
        self.session.identity.subject.clone()
    }
}

pub struct Metrics {
    pub started_at: i64,
    pub requests: AtomicU64,
    pub errors: AtomicU64,
    pub statuses: Mutex<BTreeMap<u16, u64>>,
}

impl Metrics {
    fn new() -> Self {
        Metrics {
            started_at: crate::now_ms(),
            requests: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            statuses: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn record(&self, status: u16) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        if status >= 400 {
            self.errors.fetch_add(1, Ordering::Relaxed);
        }
        if let Ok(mut statuses) = self.statuses.lock() {
            *statuses.entry(status).or_insert(0) += 1;
        }
    }
}

pub struct Platform {
    pub root: PathBuf,
    pub config: Mutex<PlatformConfig>,
    studios: Mutex<HashMap<String, Arc<Studio>>>,
    pub auth: AuthEngine,
    pub jobs: JobStore,
    pub plugins: PluginRegistry,
    pub audit: audit::AuditLog,
    pub metrics: Metrics,
    local_session: String,
}

impl Platform {
    pub fn open(root: impl AsRef<Path>) -> Result<Arc<Platform>, String> {
        let root = root.as_ref().to_path_buf();
        std::fs::create_dir_all(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
        std::fs::create_dir_all(root.join("workspaces")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("plugins")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("plugin-sources")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("backups")).map_err(|e| e.to_string())?;
        migrate_legacy(&root)?;

        let mut config = load_config(&root)?;
        let default_id = config
            .workspaces
            .first()
            .map(|w| w.id.clone())
            .unwrap_or_else(|| DEFAULT_WORKSPACE.to_string());
        if let Ok(mode) = std::env::var("GRAPHCRAFT_AUTH") {
            match mode.to_ascii_lowercase().as_str() {
                "oidc" => config.auth.mode = "oidc".into(),
                "local" => config.auth.mode = "local".into(),
                _ => {}
            }
        }
        if let Some(email) = std::env::var("GRAPHCRAFT_ADMIN_EMAIL")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            config.auth.bootstrap_admin = Some(email);
        }
        save_config(&root, &config)?;

        let auth = AuthEngine::new(config.auth.providers.clone());
        let local = auth.create_session(
            Identity {
                subject: "local:operator".into(),
                email: "local@graphcraft".into(),
                name: "Local operator".into(),
                picture: None,
                groups: vec!["graphcraft-admins".into()],
                provider: "local".into(),
                claims: serde_json::json!({ "local": true }),
            },
            365 * 24 * 3600,
        );

        let jobs = JobStore::open(&root).map_err(|e| e.to_string())?;
        let plugins = PluginRegistry::open(root.join("plugins")).map_err(|e| e.to_string())?;
        let audit = audit::AuditLog::open(root.clone())?;
        let platform = Arc::new(Platform {
            root: root.clone(),
            config: Mutex::new(config),
            studios: Mutex::new(HashMap::new()),
            auth,
            jobs,
            plugins,
            audit,
            metrics: Metrics::new(),
            local_session: local.id.clone(),
        });
        // Ensure the bootstrap workspace exists on disk without paying the
        // seed cost twice when it is already there.
        let _ = platform.studio(&default_id);
        worker::start(platform.clone());
        Ok(platform)
    }

    pub fn config(&self) -> PlatformConfig {
        self.config
            .lock()
            .map(|c| c.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    pub fn save_config(&self) -> Result<(), String> {
        let config = self.config();
        save_config(&self.root, &config)
    }

    pub fn studio(&self, id: &str) -> Result<Arc<Studio>, String> {
        if !self.config().workspaces.iter().any(|w| w.id == id) {
            return Err(format!("workspace {id} does not exist"));
        }
        if let Some(existing) = self
            .studios
            .lock()
            .map_err(|_| "workspace lock poisoned".to_string())?
            .get(id)
            .cloned()
        {
            return Ok(existing);
        }
        let dir = self.workspace_dir(id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let studio = Studio::open(&dir)?;
        let mut map = self
            .studios
            .lock()
            .map_err(|_| "workspace lock poisoned".to_string())?;
        Ok(map.entry(id.to_string()).or_insert(studio).clone())
    }

    pub fn workspace_dir(&self, id: &str) -> PathBuf {
        self.root.join("workspaces").join(id)
    }

    pub fn local_session(&self) -> Option<Session> {
        self.auth.session(&self.local_session)
    }

    pub fn is_local(&self) -> bool {
        let config = self.config();
        config.auth.mode != "oidc" || config.auth.providers.is_empty()
    }

    pub fn provider(&self, id: &str) -> Option<Provider> {
        self.config()
            .auth
            .providers
            .into_iter()
            .find(|p| p.id == id)
    }

    pub fn membership_for(&self, identity: &Identity, workspace: &str) -> Option<Membership> {
        let config = self.config();
        let email = identity.email.to_ascii_lowercase();
        let subject = identity.subject.to_ascii_lowercase();
        config
            .memberships
            .iter()
            .find(|m| {
                m.workspace == workspace
                    && (m.subject.to_ascii_lowercase() == subject
                        || (!m.email.is_empty() && m.email.to_ascii_lowercase() == email))
            })
            .cloned()
    }

    pub fn memberships_for(&self, identity: &Identity) -> Vec<Membership> {
        let config = self.config();
        let email = identity.email.to_ascii_lowercase();
        let subject = identity.subject.to_ascii_lowercase();
        config
            .memberships
            .iter()
            .filter(|m| {
                m.subject.to_ascii_lowercase() == subject
                    || (!m.email.is_empty() && m.email.to_ascii_lowercase() == email)
            })
            .cloned()
            .collect()
    }

    pub fn is_bootstrap_admin(&self, identity: &Identity) -> bool {
        self.config()
            .auth
            .bootstrap_admin
            .as_deref()
            .is_some_and(|email| email.eq_ignore_ascii_case(&identity.email))
    }

    pub fn is_platform_admin(&self, identity: &Identity) -> bool {
        if identity.provider == "local" || self.is_local() {
            return true;
        }
        self.is_bootstrap_admin(identity)
            || self
                .memberships_for(identity)
                .iter()
                .any(|m| Role::parse(&m.role) == Some(Role::Admin))
    }

    pub fn visible_workspaces(&self, identity: &Identity) -> Vec<WorkspaceRecord> {
        let config = self.config();
        if self.is_platform_admin(identity) {
            return config.workspaces.clone();
        }
        let ids: Vec<String> = self
            .memberships_for(identity)
            .into_iter()
            .map(|m| m.workspace)
            .collect();
        config
            .workspaces
            .into_iter()
            .filter(|w| ids.contains(&w.id))
            .collect()
    }

    pub fn active_workspace(
        &self,
        identity: &Identity,
        requested: Option<&str>,
    ) -> Result<String, String> {
        let visible = self.visible_workspaces(identity);
        if visible.is_empty() {
            return Err("no workspace membership".into());
        }
        if let Some(id) = requested {
            if visible.iter().any(|w| w.id == id) {
                return Ok(id.to_string());
            }
            return Err(format!("not a member of workspace {id}"));
        }
        Ok(visible[0].id.clone())
    }

    pub fn role(&self, identity: &Identity, workspace: &str) -> Role {
        if self.is_platform_admin(identity) {
            return Role::Admin;
        }
        self.membership_for(identity, workspace)
            .and_then(|m| Role::parse(&m.role))
            .unwrap_or(Role::Viewer)
    }

    /// First OIDC login: map groups to a role, bootstrap the first admin, and
    /// attach the identity to every existing workspace for group admins.
    pub fn ensure_membership(
        &self,
        identity: &Identity,
        provider: Option<&Provider>,
    ) -> Result<(), String> {
        if self.memberships_for(identity).is_empty() {
            let default = self
                .config()
                .workspaces
                .first()
                .map(|w| w.id.clone())
                .unwrap_or_else(|| DEFAULT_WORKSPACE.to_string());
            let group_role =
                provider.and_then(|p| graphcraft_auth::role_from_groups(p, &identity.groups));
            let no_admin = !self.config().memberships.iter().any(|m| {
                m.subject != "local:operator" && Role::parse(&m.role) == Some(Role::Admin)
            });
            let role =
                if self.is_bootstrap_admin(identity) || no_admin || group_role == Some(Role::Admin)
                {
                    Role::Admin
                } else {
                    group_role.unwrap_or(Role::Viewer)
                };
            let workspaces: Vec<String> = if role == Role::Admin {
                self.config().workspaces.into_iter().map(|w| w.id).collect()
            } else {
                vec![default]
            };
            let mut config = self
                .config
                .lock()
                .map_err(|_| "config lock poisoned".to_string())?;
            for workspace in workspaces {
                config.memberships.push(Membership {
                    subject: identity.subject.clone(),
                    email: identity.email.clone(),
                    name: identity.name.clone(),
                    workspace,
                    role: role.as_str().into(),
                    source: provider
                        .map(|p| p.id.clone())
                        .unwrap_or_else(|| "oidc".into()),
                });
            }
            drop(config);
            self.save_config()?;
        } else {
            // Keep display fields fresh.
            let mut config = self
                .config
                .lock()
                .map_err(|_| "config lock poisoned".to_string())?;
            let email = identity.email.to_ascii_lowercase();
            let subject = identity.subject.to_ascii_lowercase();
            for m in &mut config.memberships {
                if m.subject.to_ascii_lowercase() == subject
                    || (!m.email.is_empty() && m.email.to_ascii_lowercase() == email)
                {
                    m.email = identity.email.clone();
                    m.name = identity.name.clone();
                }
            }
            drop(config);
            self.save_config()?;
        }
        Ok(())
    }

    pub fn authenticate(&self, req: &Request) -> Option<Session> {
        if self.is_local() {
            return self.local_session();
        }
        let sid = req.cookies.get("gc_session")?;
        self.auth.session(sid)
    }

    pub fn access(&self, session: Session, req: &Request) -> Result<Access, String> {
        let requested = req
            .headers
            .get("x-graphcraft-workspace")
            .or_else(|| req.cookies.get("gc_workspace"))
            .map(String::as_str);
        let workspace = self.active_workspace(&session.identity, requested)?;
        let role = self.role(&session.identity, &workspace);
        let admin = role == Role::Admin || self.is_platform_admin(&session.identity);
        Ok(Access {
            session,
            workspace,
            role,
            admin,
        })
    }

    pub fn base_url(&self, req: &Request) -> String {
        if let Ok(url) = std::env::var("GRAPHCRAFT_PUBLIC_URL") {
            if !url.trim().is_empty() {
                return url.trim_end_matches('/').to_string();
            }
        }
        let host = req
            .headers
            .get("host")
            .cloned()
            .unwrap_or_else(|| "127.0.0.1:8790".into());
        let secure = req
            .headers
            .get("x-forwarded-proto")
            .is_some_and(|p| p.eq_ignore_ascii_case("https"))
            || self.config().auth.cookie_secure;
        format!("{}://{host}", if secure { "https" } else { "http" })
    }

    pub fn add_workspace(
        &self,
        id: &str,
        name: &str,
        identity: &Identity,
    ) -> Result<WorkspaceRecord, String> {
        validate_id(id)?;
        let record = WorkspaceRecord {
            id: id.into(),
            name: name.into(),
            created_at: crate::now_ms(),
            created_by: identity.email.clone(),
        };
        {
            let mut config = self.config.lock().map_err(|_| "config lock".to_string())?;
            if config.workspaces.iter().any(|w| w.id == id) {
                return Err(format!("workspace {id} already exists"));
            }
            config.workspaces.push(record.clone());
            config.memberships.push(Membership {
                subject: identity.subject.clone(),
                email: identity.email.clone(),
                name: identity.name.clone(),
                workspace: id.into(),
                role: "admin".into(),
                source: "creator".into(),
            });
        }
        self.save_config()?;
        self.studio(id)?;
        Ok(record)
    }

    pub fn remove_workspace(&self, id: &str) -> Result<(), String> {
        if id == DEFAULT_WORKSPACE {
            return Err("the default workspace cannot be removed".into());
        }
        {
            let mut config = self.config.lock().map_err(|_| "config lock".to_string())?;
            if !config.workspaces.iter().any(|w| w.id == id) {
                return Err(format!("workspace {id} does not exist"));
            }
            config.workspaces.retain(|w| w.id != id);
            config.memberships.retain(|m| m.workspace != id);
        }
        self.save_config()?;
        // Move rather than delete: workspace data is user data.
        let source = self.workspace_dir(id);
        if source.exists() {
            let dest = self
                .root
                .join("backups")
                .join(format!("{id}-{}", crate::now_ms()));
            std::fs::rename(&source, &dest).map_err(|e| e.to_string())?;
        }
        self.studios
            .lock()
            .map_err(|_| "workspace lock".to_string())?
            .remove(id);
        Ok(())
    }

    pub fn plugin_tool_defs(&self, admin: bool) -> Vec<graphcraft_agent::ToolDef> {
        let mut tools = Vec::new();
        for plugin in self.plugins.list().into_iter().filter(|p| p.enabled) {
            for tool in &plugin.manifest.tools {
                tools.push(graphcraft_agent::ToolDef {
                    name: graphcraft_plugins::plugin_tool_name(&plugin.manifest.id, &tool.name),
                    description: format!("[{} plugin] {}", plugin.manifest.name, tool.description),
                    parameters: tool.input_schema.clone(),
                });
            }
        }
        if admin {
            tools.extend(platform_tool_defs());
        }
        tools
    }

    pub fn plugin_call(
        &self,
        id: &str,
        tool: &str,
        args: &serde_json::Value,
        workspace: &str,
        user: &str,
    ) -> Result<serde_json::Value, String> {
        let plugin = self
            .plugins
            .get(id)
            .ok_or_else(|| format!("plugin {id} is not installed"))?;
        if !plugin.enabled {
            return Err(format!("plugin {id} is disabled"));
        }
        let manifest = &plugin.manifest;
        let dir = self.plugins_root().join(id);
        let mut secrets = BTreeMap::new();
        if let Ok(text) = std::fs::read_to_string(self.root.join("plugin-secrets.json")) {
            if let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&text) {
                for (env, key) in &manifest.secret_env {
                    if manifest
                        .capabilities
                        .iter()
                        .any(|c| c == &format!("secrets:{key}"))
                    {
                        if let Some(value) = map.get(key) {
                            secrets.insert(env.clone(), value.clone());
                        }
                    }
                }
            }
        }
        let config = std::fs::read_to_string(dir.join("config.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        let context = graphcraft_plugins::HostContext {
            workspace: workspace.to_string(),
            lake_root: self.workspace_dir(workspace).display().to_string(),
            user: user.to_string(),
            config,
            secrets,
        };
        graphcraft_plugins::call_tool(
            &plugin,
            tool,
            args,
            &context,
            std::time::Duration::from_secs(30),
        )
        .map_err(|e| e.to_string())
    }

    pub fn plugins_root(&self) -> PathBuf {
        self.root.join("plugins")
    }

    /// Scaffold into a staging directory; `plugin_install` copies a staged
    /// plugin into the live registry. This avoids copying a directory onto
    /// itself when an agent scaffolds and immediately installs.
    pub fn scaffold_plugin(
        &self,
        id: &str,
        kind: graphcraft_plugins::PluginKind,
    ) -> Result<PathBuf, String> {
        let staging =
            PluginRegistry::open(self.root.join("plugin-sources")).map_err(|e| e.to_string())?;
        staging.scaffold(id, kind).map_err(|e| e.to_string())
    }

    pub fn plugin_source_dir(&self, id: &str) -> PathBuf {
        let staged = self.root.join("plugin-sources").join(id);
        if staged.exists() {
            staged
        } else {
            self.plugins_root().join(id)
        }
    }

    pub fn backup(&self, workspace: &str) -> Result<PathBuf, String> {
        let source = self.workspace_dir(workspace);
        if !source.exists() {
            return Err("workspace has no data yet".into());
        }
        let dest = self
            .root
            .join("backups")
            .join(format!("{workspace}-{}", crate::now_ms()));
        copy_dir(&source, &dest)?;
        Ok(dest)
    }

    pub fn lineage(&self, workspace: &str) -> Result<serde_json::Value, String> {
        let studio = self.studio(workspace)?;
        let pipelines = studio.pipelines.list().map_err(|e| e.to_string())?;
        let mut tables: Vec<serde_json::Value> = Vec::new();
        let mut edges = Vec::new();
        for summary in pipelines {
            let pipeline = studio
                .pipelines
                .get(&summary.id)
                .map_err(|e| e.to_string())?;
            let mut sources = Vec::new();
            let mut sinks = Vec::new();
            for node in &pipeline.nodes {
                let db = node.config.get("database").and_then(|v| v.as_str());
                let table = node.config.get("table").and_then(|v| v.as_str());
                if let (Some(db), Some(table)) = (db, table) {
                    let name = format!("{db}.{table}");
                    if !tables.iter().any(|t| t["name"] == name) {
                        tables.push(
                            serde_json::json!({ "database": db, "name": table, "ref": name }),
                        );
                    }
                    if node.kind == graphcraft_pipelines::NodeKind::Source {
                        sources.push(name.clone());
                    }
                    if node.kind == graphcraft_pipelines::NodeKind::Sink {
                        sinks.push(name);
                    }
                }
            }
            for from in &sources {
                for to in &sinks {
                    edges.push(serde_json::json!({
                        "from": from, "to": to, "pipeline": pipeline.name, "pipeline_id": pipeline.id
                    }));
                }
            }
        }
        Ok(serde_json::json!({ "tables": tables, "edges": edges }))
    }

    pub fn metrics_text(&self, workspace: &str) -> String {
        let config = self.config();
        let mut out = String::new();
        out.push_str("# HELP graphcraft_uptime_seconds Process uptime.\n");
        out.push_str("# TYPE graphcraft_uptime_seconds gauge\n");
        out.push_str(&format!(
            "graphcraft_uptime_seconds {}\n",
            (crate::now_ms() - self.metrics.started_at) / 1000
        ));
        out.push_str("# TYPE graphcraft_requests_total counter\n");
        out.push_str(&format!(
            "graphcraft_requests_total {}\n",
            self.metrics.requests.load(Ordering::Relaxed)
        ));
        out.push_str("# TYPE graphcraft_request_errors_total counter\n");
        out.push_str(&format!(
            "graphcraft_request_errors_total {}\n",
            self.metrics.errors.load(Ordering::Relaxed)
        ));
        if let Ok(statuses) = self.metrics.statuses.lock() {
            for (status, count) in statuses.iter() {
                out.push_str(&format!(
                    "graphcraft_responses_total{{status=\"{status}\"}} {count}\n"
                ));
            }
        }
        let jobs = self.jobs.list(Some(workspace));
        let queued = jobs
            .iter()
            .filter(|j| j.status == graphcraft_jobs::JobStatus::Queued)
            .count();
        let running = jobs
            .iter()
            .filter(|j| j.status == graphcraft_jobs::JobStatus::Running)
            .count();
        out.push_str("# TYPE graphcraft_jobs gauge\n");
        out.push_str(&format!("graphcraft_jobs{{state=\"queued\"}} {queued}\n"));
        out.push_str(&format!("graphcraft_jobs{{state=\"running\"}} {running}\n"));
        out.push_str("# TYPE graphcraft_workspaces gauge\n");
        out.push_str(&format!(
            "graphcraft_workspaces {}\n",
            config.workspaces.len()
        ));
        if let Ok(studio) = self.studio(workspace) {
            if let Ok(tables) = studio.lake.databases() {
                let count: usize = tables
                    .iter()
                    .filter_map(|db| studio.lake.tables(db).ok())
                    .map(|t| t.len())
                    .sum();
                out.push_str("# TYPE graphcraft_tables gauge\n");
                out.push_str(&format!("graphcraft_tables {count}\n"));
            }
            out.push_str("# TYPE graphcraft_pipelines gauge\n");
            out.push_str(&format!(
                "graphcraft_pipelines {}\n",
                studio.pipelines.list().map(|p| p.len()).unwrap_or(0)
            ));
            out.push_str("# TYPE graphcraft_streams gauge\n");
            out.push_str(&format!(
                "graphcraft_streams {}\n",
                studio.streams.list().map(|s| s.len()).unwrap_or(0)
            ));
        }
        out
    }
}

/// A pre-platform Studio root had `warehouse/` directly at the top. Move the
/// data into `workspaces/contoso/` once so upgrades do not look like data loss.
fn migrate_legacy(root: &Path) -> Result<(), String> {
    if root.join("platform.json").exists() || !root.join("warehouse").exists() {
        return Ok(());
    }
    let legacy = root.join("workspaces").join(DEFAULT_WORKSPACE);
    std::fs::create_dir_all(&legacy).map_err(|e| e.to_string())?;
    for name in [
        "warehouse",
        "streams",
        "pipelines",
        "reports",
        "agent.json",
        "secrets.json",
        "audit.jsonl",
    ] {
        let from = root.join(name);
        if from.exists() {
            let to = legacy.join(name);
            if !to.exists() {
                std::fs::rename(&from, &to)
                    .map_err(|e| format!("migrate legacy {}: {e}", from.display()))?;
            }
        }
    }
    Ok(())
}

fn default_config(root: &Path) -> PlatformConfig {
    let now = crate::now_ms();
    let bootstrap = std::env::var("GRAPHCRAFT_ADMIN_EMAIL")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let mode = std::env::var("GRAPHCRAFT_AUTH").unwrap_or_else(|_| "local".into());
    let mode = if mode == "oidc" { "oidc" } else { "local" }.to_string();
    let _ = root;
    PlatformConfig {
        version: 1,
        auth: AuthConfig {
            mode,
            cookie_secure: std::env::var("GRAPHCRAFT_COOKIE_SECURE")
                .ok()
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true")),
            session_hours: 12,
            bootstrap_admin: bootstrap.clone(),
            providers: Vec::new(),
        },
        workspaces: vec![WorkspaceRecord {
            id: DEFAULT_WORKSPACE.into(),
            name: "Contoso Sales".into(),
            created_at: now,
            created_by: "bootstrap".into(),
        }],
        memberships: vec![Membership {
            subject: bootstrap.clone().unwrap_or_else(|| "local:operator".into()),
            email: bootstrap
                .clone()
                .unwrap_or_else(|| "local@graphcraft".into()),
            name: "Bootstrap admin".into(),
            workspace: DEFAULT_WORKSPACE.into(),
            role: "admin".into(),
            source: "bootstrap".into(),
        }],
    }
}

fn load_config(root: &Path) -> Result<PlatformConfig, String> {
    let path = root.join("platform.json");
    if !path.exists() {
        return Ok(default_config(root));
    }
    let text =
        std::fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut config: PlatformConfig =
        serde_json::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display()))?;
    if config.workspaces.is_empty() {
        config.workspaces.push(WorkspaceRecord {
            id: DEFAULT_WORKSPACE.into(),
            name: "Contoso Sales".into(),
            created_at: crate::now_ms(),
            created_by: "bootstrap".into(),
        });
    }
    Ok(config)
}

fn save_config(root: &Path, config: &PlatformConfig) -> Result<(), String> {
    let path = root.join("platform.json");
    let tmp = root.join("platform.json.tmp");
    let bytes = serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        || id.starts_with('-')
        || id.starts_with('_')
    {
        return Err("workspace id must match [a-z0-9][a-z0-9_-]{0,63}".into());
    }
    Ok(())
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn platform_tool_defs() -> Vec<graphcraft_agent::ToolDef> {
    use serde_json::json;
    let schema = |props: serde_json::Value, required: &[&str]| json!({ "type": "object", "properties": props, "required": required });
    vec![
        graphcraft_agent::ToolDef {
            name: "plugin_list".into(),
            description: "List installed GraphCraft plugins with kind, version, capabilities, tools and enabled state.".into(),
            parameters: schema(json!({}), &[]),
        },
        graphcraft_agent::ToolDef {
            name: "plugin_guide".into(),
            description: "Return the GraphCraft plugin authoring guide. Call this before writing a plugin so the manifest and JSON-RPC loop match the host.".into(),
            parameters: schema(json!({}), &[]),
        },
        graphcraft_agent::ToolDef {
            name: "plugin_scaffold".into(),
            description: "Create a plugin starter in the staging directory (manifest.json, plugin.py, README.md). kind is connector, tool or visual. Edit it with plugin_write_file, then install it.".into(),
            parameters: schema(json!({ "id": {"type":"string"}, "kind": {"type":"string"} }), &["id","kind"]),
        },
        graphcraft_agent::ToolDef {
            name: "plugin_write_file".into(),
            description: "Write a text file inside an existing plugin directory. Use after plugin_scaffold to implement or edit the plugin. Paths cannot escape the plugin directory.".into(),
            parameters: schema(json!({ "id": {"type":"string"}, "path": {"type":"string"}, "content": {"type":"string"} }), &["id","path","content"]),
        },
        graphcraft_agent::ToolDef {
            name: "plugin_read_file".into(),
            description: "Read a text file inside a plugin directory.".into(),
            parameters: schema(json!({ "id": {"type":"string"}, "path": {"type":"string"} }), &["id","path"]),
        },
        graphcraft_agent::ToolDef {
            name: "plugin_install".into(),
            description: "Install a plugin from a local directory containing manifest.json.".into(),
            parameters: schema(json!({ "path": {"type":"string"} }), &["path"]),
        },
        graphcraft_agent::ToolDef {
            name: "plugin_enable".into(),
            description: "Enable or disable an installed plugin.".into(),
            parameters: schema(json!({ "id": {"type":"string"}, "enabled": {"type":"boolean"} }), &["id","enabled"]),
        },
        graphcraft_agent::ToolDef {
            name: "plugin_call".into(),
            description: "Call one tool on an installed plugin. Use plugin_list to discover tool names.".into(),
            parameters: schema(json!({ "id": {"type":"string"}, "tool": {"type":"string"}, "args": {"type":"object"} }), &["id","tool"]),
        },
    ]
}
