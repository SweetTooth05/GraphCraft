# GraphCraft Platform — build contract

GraphCraft becomes an internal platform: OIDC identity, workspace-scoped RBAC,
durable jobs, an audit trail, and an out-of-process plugin SDK that agents can
author on request.

Two new crates carry the reusable pieces; `graphcraft-studio` integrates them.

- `graphcraft-auth` — OIDC discovery/PKCE/token validation, sessions, roles,
  capabilities, IdP identity (Okta, Microsoft Entra, Google, generic OIDC).
- `graphcraft-plugins` — plugin manifest, registry, JSON-RPC stdio host,
  scaffolding, plugin-building guide.
- `graphcraft-jobs` — a durable job queue (JSON file, atomic writes) with
  queue/claim/complete/fail/cancel and per-workspace listing.
- `graphcraft-studio` — platform config, workspaces, HTTP auth middleware,
  RBAC enforcement, audit, job worker, plugin tools for the agent, admin API.

## On-disk platform layout

```
<root>/
  platform.json                 # auth providers, workspaces, memberships
  jobs.json                     # durable job queue
  audit-platform.jsonl           # auth/platform events
  plugins/
    <plugin-id>/manifest.json
    <plugin-id>/...             # installed plugin files
  plugin-sources/
    <plugin-id>/...             # agent scaffold staging before install
  plugin-secrets.json           # optional plugin secrets, keyed by declared name
  workspaces/
    <workspace-id>/
      warehouse/ ...            # existing Studio layout
      streams/ pipelines/ reports/ agent.json secrets.json
      audit.jsonl
  backups/                      # admin copy of a workspace
```

`platform.json`:

```json
{
  "version": 1,
  "auth": {
    "mode": "local",            // "local" | "oidc"
    "cookie_secure": false,
    "session_hours": 12,
    "bootstrap_admin": "you@company.com",
    "providers": [
      {
        "id": "okta",
        "label": "Okta",
        "kind": "okta",
        "issuer": "https://company.okta.com/oauth2/default",
        "client_id": "...",
        "client_secret_env": "OKTA_CLIENT_SECRET",
        "scopes": ["openid", "profile", "email", "groups"],
        "admin_group": "graphcraft-admins",
        "editor_group": "graphcraft-editors"
      }
    ]
  },
  "workspaces": [
    { "id": "contoso", "name": "Contoso Sales", "created_at": 0, "created_by": "bootstrap" }
  ],
  "memberships": [
    { "subject": "you@company.com", "email": "you@company.com", "name": "You",
      "workspace": "contoso", "role": "admin", "source": "bootstrap" }
  ]
}
```

`mode: local` is the default when no providers exist. It authenticates every
request as `Local operator` with admin on all workspaces, so development and the
existing tests/demo still work. Setting `GRAPHCRAFT_AUTH=oidc` or adding
providers switches to OIDC.

## `graphcraft-auth` API

```rust
pub enum ProviderKind { Okta, Azure, Google, Oidc }
pub struct Provider {
    pub id: String, pub label: String, pub kind: ProviderKind,
    pub issuer: String, pub client_id: String,
    pub client_secret_env: Option<String>,
    pub scopes: Vec<String>,
    pub admin_group: Option<String>,
    pub editor_group: Option<String>,
}
pub struct ProviderInfo { pub id, pub label, pub kind, pub issuer }

pub struct LoginStart { pub url: String }
pub struct Identity {
    pub subject: String, pub email: String, pub name: String,
    pub picture: Option<String>, pub groups: Vec<String>,
    pub provider: String, pub claims: serde_json::Value,
}
pub struct Session {
    pub id: String, pub identity: Identity,
    pub created_at: i64, pub expires_at: i64,
}
pub enum Role { Admin, Editor, Operator, Viewer }
impl Role {
    pub fn parse(s: &str) -> Option<Role>;
    pub fn as_str(self) -> &'static str;
    pub fn allows(self, capability: Capability) -> bool;
}
pub enum Capability { Read, Write, Run, Agent, Admin }

pub struct AuthEngine { /* provider metadata cache, pending logins, sessions */ }
impl AuthEngine {
    pub fn new(providers: Vec<Provider>) -> AuthEngine;
    pub fn providers(&self) -> Vec<ProviderInfo>;
    pub fn begin(&self, provider_id: &str, redirect_uri: &str, next: &str) -> Result<LoginStart, AuthError>;
    pub fn complete(&self, provider_id: &str, code: &str, state: &str, redirect_uri: &str) -> Result<Identity, AuthError>;
    pub fn create_session(&self, identity: Identity, ttl_seconds: u64) -> Session;
    pub fn session(&self, id: &str) -> Option<Session>;
    pub fn remove_session(&self, id: &str);
}
pub fn role_from_groups(provider: &Provider, groups: &[String]) -> Option<Role>;
```

- OIDC discovery from `<issuer>/.well-known/openid-configuration`; endpoints from
  discovery, not hard-coded.
- Authorization Code + PKCE S256, state and nonce stored server-side with a
  10-minute expiry; `begin` returns the URL and remembers the attempt.
- Token exchange is `application/x-www-form-urlencoded`, client secret from the
  configured env var. Validate the ID token signature against JWKS (RS256),
  `iss`, `aud`, `exp`, `iat` and `nonce`; then fill email/name/groups from ID
  token or userinfo.
- Google issuer `https://accounts.google.com`, Azure issuer
  `https://login.microsoftonline.com/<tenant>/v2.0`, Okta issuer
  `https://<domain>/oauth2/<auth-server>`; discovery handles the rest.
- Error messages must never contain tokens or client secrets.
- Tests: URL construction/PKCE/state expiry, role mapping, session expiry,
  JWT validation with a locally generated RSA key (jsonwebtoken) and a mock
  discovery/JWKS fetch if practical. At least 10 tests.

## `graphcraft-plugins` API

```rust
pub enum PluginKind { Connector, Tool, Visual }
pub struct Entrypoint { pub command: String, pub args: Vec<String>, pub cwd: Option<String> }
pub struct PluginTool {
    pub name: String, pub description: String,
    pub input_schema: serde_json::Value,
}
pub struct PluginManifest {
    pub id: String, pub name: String, pub version: String,
    pub description: String, pub kind: PluginKind,
    pub capabilities: Vec<String>,
    pub entrypoint: Entrypoint,
    pub config_schema: serde_json::Value,
    pub secret_env: std::collections::BTreeMap<String, String>,
    pub tools: Vec<PluginTool>,
}
pub struct InstalledPlugin { pub manifest: PluginManifest, pub enabled: bool,
    pub installed_at: i64, pub path: String, pub last_error: Option<String> }
pub struct PluginRegistry { /* root */ }
impl PluginRegistry {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PluginError>;
    pub fn list(&self) -> Vec<InstalledPlugin>;
    pub fn get(&self, id: &str) -> Option<InstalledPlugin>;
    pub fn install(&self, source_dir: &Path) -> Result<InstalledPlugin, PluginError>;
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<InstalledPlugin, PluginError>;
    pub fn remove(&self, id: &str) -> Result<(), PluginError>;
    pub fn scaffold(&self, id: &str, kind: PluginKind) -> Result<PathBuf, PluginError>;
}
pub struct HostContext {
    pub workspace: String,
    pub lake_root: String,
    pub user: String,
    pub config: serde_json::Value,
    pub secrets: std::collections::BTreeMap<String, String>,
}
pub fn call_tool(plugin: &InstalledPlugin, tool: &str, args: &serde_json::Value,
                 context: &HostContext, timeout: std::time::Duration)
                 -> Result<serde_json::Value, PluginError>;
pub fn plugin_tool_name(plugin_id: &str, tool: &str) -> String;
pub const GUIDE: &str = include_str!("../GUIDE.md");
```

Protocol: newline-delimited JSON-RPC 2.0 over stdin/stdout. The host spawns the
entrypoint once per call, sends `initialize` with `{protocol:1, context}`, reads
the response, sends `tools/call` `{name,args,context}`, reads the response, then
closes. Unknown methods/tool errors are JSON-RPC errors. Timeouts kill the child.
Manifests validate id/version/kind/tools/capabilities; install copies the whole
source directory into `plugins/<id>` atomically (reject paths escaping source).
`scaffold` writes a runnable Python plugin (`plugin.py`), `manifest.json` and
`README.md` for the requested kind, with a `ping` tool and a REST-fetch example
for connectors.

### Plugin guide

`GUIDE.md` is the agent-facing skill: exact manifest schema, stdio loop,
capability strings (`lake.read`, `lake.write`, `network`, `secrets:<name>`),
security rules, testing recipe, and examples for a connector, operator tool and
visual metadata plugin. It must be directly usable as an AI skill prompt. The
Studio `plugin_guide` tool returns this text; `plugin_scaffold` creates the
starting files.

## `graphcraft-jobs` API

```rust
pub enum JobStatus { Queued, Running, Ok, Error, Cancelled }
pub struct Job {
    pub id: String, pub workspace: String, pub kind: String,
    pub payload: serde_json::Value, pub status: JobStatus,
    pub created_at: i64, pub started_at: Option<i64>, pub finished_at: Option<i64>,
    pub attempts: u32, pub max_attempts: u32, pub actor: String,
    pub result: Option<serde_json::Value>, pub error: Option<String>,
}
pub struct JobStore { /* root, jobs.json, Mutex */ }
impl JobStore {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, JobError>;
    pub fn enqueue(&self, workspace: &str, kind: &str, payload: Value, actor: &str) -> Result<Job, JobError>;
    pub fn list(&self, workspace: Option<&str>) -> Vec<Job>;
    pub fn get(&self, id: &str) -> Option<Job>;
    pub fn claim_next(&self) -> Option<Job>;       // Queued -> Running, attempts += 1
    pub fn complete(&self, id: &str, result: Value) -> Result<Job, JobError>;
    pub fn fail(&self, id: &str, error: &str) -> Result<Job, JobError>; // requeue until max_attempts
    pub fn cancel(&self, id: &str) -> Result<Job, JobError>;
}
```

Jobs persist across restarts; atomic file writes; stale `Running` jobs are
requeued on open. Tests for round trip, claim ordering, retry limit, cancel,
reopen and stale recovery.

## `graphcraft-studio` integration

### Auth and session

- Cookie `gc_session` (HttpOnly, SameSite=Lax, Secure when configured, opaque
  32-byte id from UUIDs). Cookie `gc_workspace` chooses the active workspace.
- `GET /auth/login?provider=<id>&next=/` → 302 to IdP.
- `GET /auth/callback?code=...&state=...` → exchange, auto-provision membership
  (bootstrap admin, group mapping, otherwise viewer on default workspace),
  create session, set cookies, 302 to `next`.
- `POST /auth/logout` clears cookies.
- API token support is out of scope for this pass; session/OIDC only.
- Origin check on mutating requests; `OPTIONS` unauthenticated; static assets and
  `/api/auth/providers` public.
- `local` mode bypasses the redirect and returns the local admin principal.

### Platform API (all admin unless noted)

```
GET  /api/auth/me                     -> {user,workspaces,active,auth:{mode,providers}}
GET  /api/auth/providers             -> provider list (public)
POST /api/platform/select-workspace  {workspace} (member)
GET  /api/platform/workspaces        -> workspaces user can see
POST /api/platform/workspaces        {id,name}
DELETE /api/platform/workspaces/{id}
GET  /api/platform/members           -> memberships
POST /api/platform/members           {subject,email,name,workspace,role}
DELETE /api/platform/members/{subject}/{workspace}
GET  /api/platform/plugins
POST /api/platform/plugins/install   {path}
POST /api/platform/plugins/scaffold  {id,kind} -> {path}
POST /api/platform/plugins/{id}/enable {enabled}
DELETE /api/platform/plugins/{id}
POST /api/platform/plugins/{id}/call {tool,args}
GET  /api/platform/audit?limit=200
GET  /api/platform/backup            {workspace?} -> {path}
GET  /api/jobs?workspace=            -> Job[]
GET  /api/jobs/{id}
POST /api/jobs                       {kind:"pipeline_run",pipeline_id}
POST /api/jobs/{id}/cancel
GET  /api/lineage                    -> {tables:[...],edges:[...]}
GET  /metrics                        -> Prometheus text
```

- RBAC middleware maps routes to capabilities: reads `Read`, lake/pipeline/
  stream/report mutations `Write`, run/flush/ingest/job-create `Run`, agent chat
  `Agent`, `/api/platform/**` `Admin` except select-workspace and `/api/auth/me`.
  A request outside the active workspace is rejected unless platform admin.
- Every mutating request and auth event appends to
  `workspaces/<id>/audit.jsonl`:
  `{at,actor,email,workspace,method,path,status,action}`.
- The job worker thread claims `pipeline_run` jobs, runs the pipeline, records
  `record_run`, stores the run JSON as the job result and updates pipeline stats.
- `/metrics` reports process uptime, request totals by status class, queue depth,
  job counts, tables, streams and pipelines for the active workspace.

### Agent tools

Add platform-aware tools to the existing tool list, available to admin only:

```
plugin_list        {}
plugin_guide       {}
plugin_scaffold    {id, kind}          # writes <root>/plugin-sources/<id>
plugin_write_file  {id, path, content} # inside the staged or installed plugin
plugin_read_file   {id, path}
plugin_install     {path}
plugin_enable      {id, enabled}
plugin_call        {id, tool, args}
```

Every enabled plugin contributes one tool named
`plugin__<plugin-id>__<tool-name>`. The tool executor parses that prefix, checks
the caller has `Agent`/`Admin`, resolves the plugin, builds `HostContext`
(workspace, lake root, actor email, config, declared secrets from the platform
secrets file) and calls the host. Plugin tools appear in `/api/tools` and in the
agent's tool list. `plugin_guide` returns the plugin skill so a user can say
“build me an SAP OData connector” and the agent can scaffold, write, install and
test it.

The system prompt gains a paragraph: plugins are agent-built; call
`plugin_guide` before writing one; after scaffolding, edit the files in the
plugin directory, then install and enable; never install untrusted third-party
code without telling the user.

## Web app additions

- Login screen when `/api/auth/me` returns 401: provider buttons from
  `/api/auth/providers`, local mode notice. Redirect flow, then workspace load.
- Top bar: workspace switcher, user avatar/name, logout. Admin menu.
- Left rail additions: Plugins; admin section (Members, Jobs, Audit).
- Plugins: cards with kind/version/capabilities/tool names/status; enable
  toggle; install-from-path dialog; scaffold dialog; “Build a plugin with the
  agent” prompt; security note. Show `plugin_guide` as an expandable reference.
- Members: membership table with role select and add form.
- Jobs: queued/running/recent table, status chips, retry/cancel, result preview,
  run-pipeline action.
- Audit: reverse-chronological table with actor, action, workspace, status.
- Workspace switcher: changes cookie via platform endpoint and reloads state.

## Deployment

- `Dockerfile`/compose already exist; add a Helm chart with Deployment, Service,
  Ingress, PVC and env-driven OIDC secrets, plus README.
- Environment: `GRAPHCRAFT_AUTH=local|oidc`, `GRAPHCRAFT_ADMIN_EMAIL`,
  `<PROVIDER>_CLIENT_SECRET`, `GRAPHCRAFT_COOKIE_SECURE=true`.
- Security notes: plugins are trusted local code today; capabilities are
  declared and audited, but process sandboxing is a later hardening step.


