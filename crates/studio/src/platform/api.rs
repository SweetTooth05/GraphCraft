//! HTTP routes owned by the platform layer: auth, workspaces, members, jobs,
//! plugins, audit, lineage and metrics.

use super::audit::{self, AuditEvent};
use super::{Access, Capability, Platform};
use crate::http::{HttpError, HttpResult, Reply, Request};
use graphcraft_auth::Role;
use graphcraft_jobs::JobStatus;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

pub fn public(platform: &Arc<Platform>, req: &Request) -> Option<HttpResult<Reply>> {
    let method = req.method.as_str();
    match (method, req.path.as_str()) {
        ("GET", "/api/health") => Some(Ok(Reply::json(json!({
            "ok": true,
            "version": env!("CARGO_PKG_VERSION"),
            "auth": platform.config().auth.mode,
        })))),
        ("GET", "/api/auth/providers") => {
            let providers = platform.auth.providers();
            Some(Ok(Reply::json(json!({
                "mode": platform.config().auth.mode,
                "providers": providers,
            }))))
        }
        ("GET", "/auth/login") => Some(login(platform, req)),
        ("GET", "/auth/callback") => Some(callback(platform, req)),
        ("POST", "/auth/logout") => {
            if let Some(sid) = req.cookies.get("gc_session") {
                platform.auth.remove_session(sid);
            }
            let reply = Reply::json(json!({ "ok": true }));
            Some(Ok(reply
                .clear_cookie("gc_session")
                .clear_cookie("gc_workspace")))
        }
        _ => None,
    }
}

pub fn authed(
    platform: &Arc<Platform>,
    access: &Access,
    req: &Request,
) -> Option<HttpResult<Reply>> {
    let method = req.method.as_str();
    let segments: Vec<&str> = req.path.split('/').filter(|s| !s.is_empty()).collect();
    let result = match (method, segments.as_slice()) {
        ("GET", ["api", "auth", "me"]) => me(platform, access),
        ("POST", ["api", "platform", "select-workspace"]) => {
            select_workspace(platform, access, req)
        }
        ("GET", ["api", "platform", "workspaces"]) => workspaces(platform, access),
        ("POST", ["api", "platform", "workspaces"]) => create_workspace(platform, access, req),
        ("DELETE", ["api", "platform", "workspaces", id]) => remove_workspace(platform, access, id),
        ("GET", ["api", "platform", "members"]) => members(platform, access),
        ("POST", ["api", "platform", "members"]) => add_member(platform, access, req),
        ("DELETE", ["api", "platform", "members", subject, workspace]) => {
            remove_member(platform, access, subject, workspace)
        }
        ("GET", ["api", "platform", "plugins"]) => plugins(platform, access),
        ("GET", ["api", "platform", "plugin-guide"]) => {
            if access.admin {
                Ok(Reply::json(json!({ "guide": graphcraft_plugins::GUIDE })))
            } else {
                Err(HttpError::new(403, "admin role required"))
            }
        }
        ("POST", ["api", "platform", "plugins", "install"]) => {
            install_plugin(platform, access, req)
        }
        ("POST", ["api", "platform", "plugins", "scaffold"]) => {
            scaffold_plugin(platform, access, req)
        }
        ("POST", ["api", "platform", "plugins", id, "enable"]) => {
            enable_plugin(platform, access, req, Some(id))
        }
        ("POST", ["api", "platform", "plugins", id, "call"]) => {
            call_plugin(platform, access, req, id)
        }
        ("DELETE", ["api", "platform", "plugins", id]) => delete_plugin(platform, access, id),
        ("GET", ["api", "platform", "audit"]) => audit_list(platform, access, req),
        ("POST", ["api", "platform", "backup"]) | ("GET", ["api", "platform", "backup"]) => {
            backup(platform, access, req)
        }
        ("GET", ["api", "lineage"]) => platform
            .lineage(&access.workspace)
            .map(Reply::json)
            .map_err(|e| HttpError::new(400, e)),
        ("GET", ["metrics"]) => Ok(Reply::text(
            200,
            "text/plain; version=0.0.4; charset=utf-8",
            platform.metrics_text(&access.workspace).into_bytes(),
        )),
        ("GET", ["api", "jobs"]) => jobs(platform, access, req),
        ("POST", ["api", "jobs"]) => enqueue_job(platform, access, req),
        ("GET", ["api", "jobs", id]) => job(platform, access, id),
        ("POST", ["api", "jobs", id, "cancel"]) => cancel_job(platform, access, id),
        ("GET", ["api", "tools"]) => {
            if access.allows(Capability::Agent) {
                Ok(Reply::json(json!(tools(platform, access))))
            } else {
                Err(HttpError::new(403, "agent permission required"))
            }
        }
        ("POST", ["api", "tools", name]) => {
            if !access.allows(Capability::Agent) {
                return Some(Err(HttpError::new(403, "agent permission required")));
            }
            let body = match req.json() {
                Ok(body) => body,
                Err(e) => return Some(Err(HttpError::new(400, e))),
            };
            let studio = match platform.studio(&access.workspace) {
                Ok(studio) => studio,
                Err(e) => return Some(Err(HttpError::new(500, e))),
            };
            let mut exec = PlatformTools {
                platform: platform.clone(),
                studio,
                access: access.clone_for_tools(),
            };
            let result = match graphcraft_agent::ToolExecutor::execute(&mut exec, name, &body) {
                Ok(result) => result,
                Err(e) => return Some(Err(HttpError::new(400, e))),
            };
            Ok(Reply::json(json!({ "result": result })))
        }
        ("POST", ["api", "agent", "chat"]) => chat(platform, access, req),
        _ => return None,
    };
    Some(result)
}

fn login(platform: &Arc<Platform>, req: &Request) -> HttpResult<Reply> {
    if platform.is_local() {
        return Err(HttpError::new(
            400,
            "OIDC is not enabled; this is a local workspace",
        ));
    }
    let provider = req
        .query
        .get("provider")
        .ok_or_else(|| HttpError::new(400, "provider is required"))?;
    let next = sanitize_next(req.query.get("next").map(String::as_str).unwrap_or("/"));
    let redirect_uri = format!("{}/auth/callback", platform.base_url(req));
    let start = platform
        .auth
        .begin(provider, &redirect_uri, &next)
        .map_err(|e| (400, e.to_string()))?;
    let secure = platform.config().auth.cookie_secure;
    Ok(Reply::redirect(start.url)
        .cookie("gc_login_provider", provider, 600, true, secure)
        .cookie("gc_login_next", &next, 600, true, secure))
}

fn callback(platform: &Arc<Platform>, req: &Request) -> HttpResult<Reply> {
    if platform.is_local() {
        return Ok(Reply::redirect("/"));
    }
    if let Some(error) = req.query.get("error") {
        let desc = req
            .query
            .get("error_description")
            .map(String::as_str)
            .unwrap_or(error);
        return Ok(error_page("Sign-in was not completed", desc));
    }
    let code = req
        .query
        .get("code")
        .ok_or_else(|| HttpError::new(400, "missing authorization code"))?;
    let state = req
        .query
        .get("state")
        .ok_or_else(|| HttpError::new(400, "missing state"))?;
    let provider_id = req
        .cookies
        .get("gc_login_provider")
        .ok_or_else(|| HttpError::new(400, "sign-in session expired; start again"))?;
    let redirect_uri = format!("{}/auth/callback", platform.base_url(req));
    let identity = platform
        .auth
        .complete(provider_id, code, state, &redirect_uri)
        .map_err(|e| (400, e.to_string()))?;
    let provider = platform.provider(provider_id);
    if let Err(e) = platform.ensure_membership(&identity, provider.as_ref()) {
        return Ok(error_page("Workspace access failed", &e));
    }
    let email = identity.email.clone();
    let name = identity.name.clone();
    let ttl = platform
        .config()
        .auth
        .session_hours
        .saturating_mul(3600)
        .max(60);
    let session = platform.auth.create_session(identity, ttl);
    let workspaces = platform.visible_workspaces(&session.identity);
    let workspace = workspaces
        .first()
        .map(|w| w.id.clone())
        .ok_or_else(|| HttpError::new(403, "no workspace membership was provisioned"))?;
    audit::log(
        &platform.audit,
        "platform",
        &name,
        &email,
        "GET",
        "/auth/callback",
        200,
        "auth.login",
    );
    let secure = platform.config().auth.cookie_secure;
    let next = sanitize_next(
        req.cookies
            .get("gc_login_next")
            .map(String::as_str)
            .unwrap_or("/"),
    );
    Ok(Reply::redirect(next)
        .cookie("gc_session", &session.id, ttl as i64, true, secure)
        .cookie("gc_workspace", &workspace, ttl as i64, true, secure)
        .clear_cookie("gc_login_provider")
        .clear_cookie("gc_login_next"))
}

fn error_page(title: &str, message: &str) -> Reply {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{}</title>\
         <style>body{{background:#0b0f14;color:#e6edf5;font:15px system-ui;display:grid;\
         place-content:center;min-height:100vh;margin:0}}main{{max-width:520px;\
         border:1px solid #1f2a37;background:#111821;border-radius:12px;padding:28px}}\
         a{{color:#4cc9f0}}</style><main><h1>{}</h1><p>{}</p><a href=\"/\">Back to GraphCraft</a></main>",
        escape(title),
        escape(title),
        escape(message)
    );
    Reply::html(body).with_header("Cache-Control", "no-store")
}

fn me(platform: &Arc<Platform>, access: &Access) -> HttpResult<Reply> {
    let identity = &access.session.identity;
    let workspaces: Vec<Value> = platform
        .visible_workspaces(identity)
        .into_iter()
        .map(|w| {
            let role = platform.role(identity, &w.id);
            json!({ "id": w.id, "name": w.name, "role": role.as_str() })
        })
        .collect();
    let active = workspaces
        .iter()
        .find(|w| w["id"] == access.workspace)
        .cloned()
        .unwrap_or_else(|| json!({ "id": access.workspace, "name": access.workspace, "role": access.role.as_str() }));
    let providers = platform.auth.providers();
    Ok(Reply::json(json!({
        "user": {
            "subject": identity.subject,
            "email": identity.email,
            "name": identity.name,
            "picture": identity.picture,
            "provider": identity.provider,
            "groups": identity.groups,
        },
        "workspaces": workspaces,
        "active": active,
        "role": access.role.as_str(),
        "admin": access.admin,
        "auth": { "mode": platform.config().auth.mode, "providers": providers },
        "root": platform.root.display().to_string(),
    })))
}

fn select_workspace(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    let body = req.json()?;
    let workspace = crate::tools::strarg(&body, "workspace")?;
    if !platform
        .visible_workspaces(&access.session.identity)
        .iter()
        .any(|w| w.id == workspace)
    {
        return Err(HttpError::new(403, "not a member of that workspace"));
    }
    let ttl = platform
        .config()
        .auth
        .session_hours
        .saturating_mul(3600)
        .max(60) as i64;
    let secure = platform.config().auth.cookie_secure;
    Ok(Reply::json(json!({ "active": workspace })).cookie(
        "gc_workspace",
        &workspace,
        ttl,
        true,
        secure,
    ))
}

fn workspaces(platform: &Arc<Platform>, access: &Access) -> HttpResult<Reply> {
    let identity = &access.session.identity;
    let items: Vec<Value> = platform
        .visible_workspaces(identity)
        .into_iter()
        .map(|w| {
            json!({
                "id": w.id, "name": w.name,
                "role": platform.role(identity, &w.id).as_str(),
                "created_at": w.created_at, "created_by": w.created_by
            })
        })
        .collect();
    Ok(Reply::json(
        json!({ "workspaces": items, "active": access.workspace }),
    ))
}

fn create_workspace(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    require_admin(access)?;
    let body = req.json()?;
    let id = crate::tools::strarg(&body, "id")?;
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let record = platform.add_workspace(&id, &name, &access.session.identity)?;
    audit::log(
        &platform.audit,
        "platform",
        &access.session.identity.name,
        &access.email(),
        "POST",
        "/api/platform/workspaces",
        200,
        "workspace.create",
    );
    Ok(Reply::json(json!(record)))
}

fn remove_workspace(platform: &Arc<Platform>, access: &Access, id: &str) -> HttpResult<Reply> {
    require_admin(access)?;
    platform.remove_workspace(id)?;
    audit::log(
        &platform.audit,
        "platform",
        &access.session.identity.name,
        &access.email(),
        "DELETE",
        &format!("/api/platform/workspaces/{id}"),
        200,
        "workspace.remove",
    );
    Ok(Reply::json(json!({ "removed": id })))
}

fn members(platform: &Arc<Platform>, access: &Access) -> HttpResult<Reply> {
    require_admin(access)?;
    let config = platform.config();
    let mut items = config.memberships;
    items.sort_by(|a, b| {
        a.workspace
            .cmp(&b.workspace)
            .then_with(|| a.email.cmp(&b.email))
    });
    Ok(Reply::json(json!(items)))
}

fn add_member(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    require_admin(access)?;
    let body = req.json()?;
    let workspace = crate::tools::strarg(&body, "workspace")?;
    let email = crate::tools::strarg(&body, "email")?;
    let role = crate::tools::strarg(&body, "role")?;
    if Role::parse(&role).is_none() {
        return Err(HttpError::new(
            400,
            "role must be admin, editor, operator or viewer",
        ));
    }
    if !platform
        .config()
        .workspaces
        .iter()
        .any(|w| w.id == workspace)
    {
        return Err(HttpError::new(404, "workspace does not exist"));
    }
    let subject = body
        .get("subject")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&email)
        .to_string();
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let membership = super::Membership {
        subject,
        email,
        name,
        workspace: workspace.clone(),
        role,
        source: "manual".into(),
    };
    {
        let mut config = platform
            .config
            .lock()
            .map_err(|_| HttpError::new(500, "config lock"))?;
        if let Some(existing) = config.memberships.iter_mut().find(|m| {
            m.workspace == membership.workspace
                && (m.subject == membership.subject
                    || m.email.eq_ignore_ascii_case(&membership.email))
        }) {
            *existing = membership.clone();
        } else {
            config.memberships.push(membership.clone());
        }
    }
    platform.save_config()?;
    audit::log(
        &platform.audit,
        &workspace,
        &access.session.identity.name,
        &access.email(),
        "POST",
        "/api/platform/members",
        200,
        "member.upsert",
    );
    Ok(Reply::json(json!(membership)))
}

fn remove_member(
    platform: &Arc<Platform>,
    access: &Access,
    subject: &str,
    workspace: &str,
) -> HttpResult<Reply> {
    require_admin(access)?;
    let subject = crate::http::percent_decode(subject);
    let workspace = crate::http::percent_decode(workspace);
    let removed = {
        let mut config = platform
            .config
            .lock()
            .map_err(|_| HttpError::new(500, "config lock"))?;
        let before = config.memberships.len();
        config.memberships.retain(|m| {
            !(m.workspace == workspace
                && (m.subject == subject || m.email.eq_ignore_ascii_case(&subject)))
        });
        before - config.memberships.len()
    };
    if removed == 0 {
        return Err(HttpError::new(404, "membership not found"));
    }
    platform.save_config()?;
    audit::log(
        &platform.audit,
        &workspace,
        &access.session.identity.name,
        &access.email(),
        "DELETE",
        "/api/platform/members",
        200,
        "member.remove",
    );
    Ok(Reply::json(json!({ "removed": removed })))
}

fn plugins(platform: &Arc<Platform>, access: &Access) -> HttpResult<Reply> {
    require_admin(access)?;
    let items: Vec<Value> = platform
        .plugins
        .list()
        .into_iter()
        .map(|p| {
            json!({
                "id": p.manifest.id,
                "name": p.manifest.name,
                "version": p.manifest.version,
                "description": p.manifest.description,
                "kind": p.manifest.kind,
                "capabilities": p.manifest.capabilities,
                "tools": p.manifest.tools,
                "enabled": p.enabled,
                "path": p.path,
                "installed_at": p.installed_at,
                "last_error": p.last_error,
            })
        })
        .collect();
    Ok(Reply::json(
        json!({ "plugins": items, "root": platform.plugins_root().display().to_string() }),
    ))
}

fn install_plugin(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    require_admin(access)?;
    let body = req.json()?;
    let path = crate::tools::strarg(&body, "path")?;
    let path = PathBuf::from(path);
    let installed = platform
        .plugins
        .install(&path)
        .map_err(|e| (400, e.to_string()))?;
    audit::log(
        &platform.audit,
        "platform",
        &access.session.identity.name,
        &access.email(),
        "POST",
        "/api/platform/plugins/install",
        200,
        "plugin.install",
    );
    Ok(Reply::json(json!(installed)))
}

fn scaffold_plugin(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    require_admin(access)?;
    let body = req.json()?;
    let id = crate::tools::strarg(&body, "id")?;
    let kind = crate::tools::strarg(&body, "kind")?;
    let kind = match kind.as_str() {
        "connector" => graphcraft_plugins::PluginKind::Connector,
        "tool" => graphcraft_plugins::PluginKind::Tool,
        "visual" => graphcraft_plugins::PluginKind::Visual,
        other => {
            return Err(HttpError::new(
                400,
                format!("unknown plugin kind {other:?}"),
            ));
        }
    };
    let path = platform.scaffold_plugin(&id, kind).map_err(|e| (400, e))?;
    audit::log(
        &platform.audit,
        "platform",
        &access.session.identity.name,
        &access.email(),
        "POST",
        "/api/platform/plugins/scaffold",
        200,
        "plugin.scaffold",
    );
    Ok(Reply::json(json!({ "path": path })))
}

fn enable_plugin(
    platform: &Arc<Platform>,
    access: &Access,
    req: &Request,
    id: Option<&str>,
) -> HttpResult<Reply> {
    require_admin(access)?;
    let body = req.json().unwrap_or_else(|_| json!({}));
    let enabled = body
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let id = id.ok_or_else(|| HttpError::new(400, "plugin id is required"))?;
    let plugin = platform
        .plugins
        .set_enabled(id, enabled)
        .map_err(|e| (400, e.to_string()))?;
    audit::log(
        &platform.audit,
        "platform",
        &access.session.identity.name,
        &access.email(),
        "POST",
        "/api/platform/plugins/enable",
        200,
        if enabled {
            "plugin.enable"
        } else {
            "plugin.disable"
        },
    );
    Ok(Reply::json(json!(plugin)))
}

fn call_plugin(
    platform: &Arc<Platform>,
    access: &Access,
    req: &Request,
    id: &str,
) -> HttpResult<Reply> {
    require_admin(access)?;
    let body = req.json()?;
    let tool = crate::tools::strarg(&body, "tool")?;
    let args = body.get("args").cloned().unwrap_or_else(|| json!({}));
    let result = platform.plugin_call(id, &tool, &args, &access.workspace, &access.email())?;
    Ok(Reply::json(json!({ "result": result })))
}

fn delete_plugin(platform: &Arc<Platform>, access: &Access, id: &str) -> HttpResult<Reply> {
    require_admin(access)?;
    platform
        .plugins
        .remove(id)
        .map_err(|e| (400, e.to_string()))?;
    audit::log(
        &platform.audit,
        "platform",
        &access.session.identity.name,
        &access.email(),
        "DELETE",
        "/api/platform/plugins",
        200,
        "plugin.remove",
    );
    Ok(Reply::json(json!({ "removed": id })))
}

fn audit_list(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    require_admin(access)?;
    let workspace = req
        .query
        .get("workspace")
        .map(String::as_str)
        .unwrap_or(&access.workspace);
    let limit = req.query_usize("limit", 200).clamp(1, 5000);
    let events: Vec<AuditEvent> = platform.audit.list(workspace, limit);
    Ok(Reply::json(json!(events)))
}

fn backup(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    require_admin(access)?;
    let workspace = req
        .query
        .get("workspace")
        .map(String::as_str)
        .unwrap_or(&access.workspace);
    let path = platform.backup(workspace)?;
    audit::log(
        &platform.audit,
        workspace,
        &access.session.identity.name,
        &access.email(),
        "POST",
        "/api/platform/backup",
        200,
        "workspace.backup",
    );
    Ok(Reply::json(json!({ "path": path })))
}

fn jobs(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    let requested = req.query.get("workspace").map(String::as_str);
    let workspace = match requested {
        Some("all") if access.admin => None,
        Some(id) if access.admin => Some(id),
        _ => Some(access.workspace.as_str()),
    };
    Ok(Reply::json(json!(platform.jobs.list(workspace))))
}

fn enqueue_job(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    if !access.allows(Capability::Run) {
        return Err(HttpError::new(403, "run permission required"));
    }
    let body = req.json()?;
    let kind = crate::tools::strarg(&body, "kind")?;
    if kind != "pipeline_run" {
        return Err(HttpError::new(400, "only pipeline_run jobs are supported"));
    }
    let pipeline_id = crate::tools::strarg(&body, "pipeline_id")?;
    let studio = platform.studio(&access.workspace)?;
    studio
        .pipelines
        .get(&pipeline_id)
        .map_err(|e| (404, e.to_string()))?;
    let payload = json!({ "pipeline_id": pipeline_id });
    let job = platform
        .jobs
        .enqueue(&access.workspace, "pipeline_run", payload, &access.email())
        .map_err(|e| (500, e.to_string()))?;
    audit::log(
        &platform.audit,
        &access.workspace,
        &access.session.identity.name,
        &access.email(),
        "POST",
        "/api/jobs",
        200,
        "job.pipeline_run.enqueue",
    );
    Ok(Reply::json(json!(job)))
}

fn job(platform: &Arc<Platform>, access: &Access, id: &str) -> HttpResult<Reply> {
    let job = platform
        .jobs
        .get(id)
        .ok_or_else(|| HttpError::new(404, "job not found"))?;
    if job.workspace != access.workspace && !access.admin {
        return Err(HttpError::new(403, "job is in another workspace"));
    }
    Ok(Reply::json(json!(job)))
}

fn cancel_job(platform: &Arc<Platform>, access: &Access, id: &str) -> HttpResult<Reply> {
    let job = platform
        .jobs
        .get(id)
        .ok_or_else(|| HttpError::new(404, "job not found"))?;
    if job.workspace != access.workspace && !access.admin {
        return Err(HttpError::new(403, "job is in another workspace"));
    }
    let job = platform.jobs.cancel(id).map_err(|e| (400, e.to_string()))?;
    Ok(Reply::json(json!(job)))
}

fn tools(platform: &Arc<Platform>, access: &Access) -> Vec<graphcraft_agent::ToolDef> {
    let mut tools = crate::tools::defs();
    tools.extend(platform.plugin_tool_defs(access.admin));
    tools
}

fn chat(platform: &Arc<Platform>, access: &Access, req: &Request) -> HttpResult<Reply> {
    if !access.allows(Capability::Agent) {
        return Err(HttpError::new(403, "agent permission required"));
    }
    let studio = platform.studio(&access.workspace)?;
    let tools = tools(platform, access);
    let executor = Box::new(PlatformTools {
        platform: platform.clone(),
        studio: studio.clone(),
        access: access.clone_for_tools(),
    });
    let system = format!(
        "{}\n\n{}",
        crate::router::SYSTEM,
        "You can also build plugins. Call plugin_guide before writing a plugin, \
         then plugin_scaffold, plugin_write_file, plugin_install and plugin_enable. \
         Plugins are local trusted code; tell the user what capabilities they declare."
    );
    crate::router::start_chat_with(&studio, req, system, tools, executor)
}

pub struct PlatformTools {
    pub platform: Arc<Platform>,
    pub studio: Arc<crate::state::Studio>,
    pub access: ToolAccess,
}

#[derive(Clone)]
pub struct ToolAccess {
    pub workspace: String,
    pub email: String,
    pub name: String,
    pub role: String,
    pub admin: bool,
    pub subject: String,
}

impl Access {
    fn clone_for_tools(&self) -> ToolAccess {
        ToolAccess {
            workspace: self.workspace.clone(),
            email: self.email(),
            name: self.session.identity.name.clone(),
            role: self.role.as_str().to_string(),
            admin: self.admin,
            subject: self.session.identity.subject.clone(),
        }
    }
}

impl graphcraft_agent::ToolExecutor for PlatformTools {
    fn execute(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let result = self.run(name, args);
        audit::log(
            &self.platform.audit,
            &self.access.workspace,
            &self.access.name,
            &self.access.email,
            "TOOL",
            &format!("/tools/{name}"),
            if result.is_ok() { 200 } else { 400 },
            &format!("tool.{name}"),
        );
        result
    }
}

impl PlatformTools {
    fn run(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        if !self.access.admin
            && matches!(
                name,
                "plugin_list"
                    | "plugin_guide"
                    | "plugin_scaffold"
                    | "plugin_install"
                    | "plugin_enable"
                    | "plugin_write_file"
                    | "plugin_read_file"
            )
        {
            return Err("plugin management requires the admin role".into());
        }
        match name {
            "plugin_list" => Ok(json!(self.platform.plugins.list())),
            "plugin_guide" => Ok(json!({ "guide": graphcraft_plugins::GUIDE })),
            "plugin_scaffold" => {
                let id = crate::tools::strarg(args, "id")?;
                let kind = crate::tools::strarg(args, "kind")?;
                let kind = match kind.as_str() {
                    "connector" => graphcraft_plugins::PluginKind::Connector,
                    "tool" => graphcraft_plugins::PluginKind::Tool,
                    "visual" => graphcraft_plugins::PluginKind::Visual,
                    other => return Err(format!("unknown plugin kind {other:?}")),
                };
                let path = self.platform.scaffold_plugin(&id, kind)?;
                Ok(
                    json!({ "path": path, "id": id, "next": "edit files with plugin_write_file, then plugin_install" }),
                )
            }
            "plugin_write_file" => {
                let id = crate::tools::strarg(args, "id")?;
                let path = crate::tools::strarg(args, "path")?;
                let content = crate::tools::strarg(args, "content")?;
                write_plugin_file(&self.platform, &id, &path, &content)?;
                Ok(json!({ "written": true }))
            }
            "plugin_read_file" => {
                let id = crate::tools::strarg(args, "id")?;
                let path = crate::tools::strarg(args, "path")?;
                let text = read_plugin_file(&self.platform, &id, &path)?;
                Ok(json!({ "content": text }))
            }
            "plugin_install" => {
                let path = crate::tools::strarg(args, "path")?;
                let plugin = self
                    .platform
                    .plugins
                    .install(std::path::Path::new(&path))
                    .map_err(|e| e.to_string())?;
                Ok(json!(plugin))
            }
            "plugin_enable" => {
                let id = crate::tools::strarg(args, "id")?;
                let enabled = args
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let plugin = self
                    .platform
                    .plugins
                    .set_enabled(&id, enabled)
                    .map_err(|e| e.to_string())?;
                Ok(json!(plugin))
            }
            "plugin_call" => {
                let id = crate::tools::strarg(args, "id")?;
                let tool = crate::tools::strarg(args, "tool")?;
                let call_args = args.get("args").cloned().unwrap_or_else(|| json!({}));
                self.platform.plugin_call(
                    &id,
                    &tool,
                    &call_args,
                    &self.access.workspace,
                    &self.access.email,
                )
            }
            other => {
                if let Some(rest) = other.strip_prefix("plugin__") {
                    let (id, tool) = rest
                        .split_once("__")
                        .ok_or_else(|| format!("invalid plugin tool name {other:?}"))?;
                    self.platform.plugin_call(
                        id,
                        tool,
                        args,
                        &self.access.workspace,
                        &self.access.email,
                    )
                } else {
                    self.studio.clone().call_tool(other, args)
                }
            }
        }
    }
}

fn write_plugin_file(
    platform: &Arc<Platform>,
    id: &str,
    path: &str,
    content: &str,
) -> Result<(), String> {
    let dir = platform.plugin_source_dir(id);
    if !dir.exists() {
        return Err(format!("plugin {id} does not exist; scaffold it first"));
    }
    let target = safe_join(&dir, path)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(target, content).map_err(|e| e.to_string())
}

fn read_plugin_file(platform: &Arc<Platform>, id: &str, path: &str) -> Result<String, String> {
    let dir = platform.plugin_source_dir(id);
    let target = safe_join(&dir, path)?;
    std::fs::read_to_string(target).map_err(|e| e.to_string())
}

fn safe_join(root: &std::path::Path, path: &str) -> Result<PathBuf, String> {
    if path.starts_with('/') || path.contains("..") || path.contains('\\') {
        return Err("plugin file path must be relative and stay inside the plugin".into());
    }
    let target = root.join(path);
    if !target.starts_with(root) {
        return Err("plugin file path escapes the plugin directory".into());
    }
    Ok(target)
}

fn require_admin(access: &Access) -> Result<(), HttpError> {
    if access.admin {
        Ok(())
    } else {
        Err(HttpError::new(403, "admin role required"))
    }
}

fn sanitize_next(next: &str) -> String {
    let next = next.trim();
    if next.starts_with("#/") {
        return format!("/{next}");
    }
    if next.starts_with('/') && !next.starts_with("//") {
        return next.to_string();
    }
    "/".into()
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn capability_for(method: &str, path: &str) -> Capability {
    if path == "/api/auth/me" || path == "/api/platform/select-workspace" {
        return Capability::Read;
    }
    if path.starts_with("/api/platform") || path.starts_with("/api/jobs") {
        return Capability::Admin;
    }
    if path.starts_with("/api/agent") {
        return Capability::Agent;
    }
    if path == "/api/tools" {
        return Capability::Agent;
    }
    if path == "/api/lake/query" {
        return Capability::Read;
    }
    if method == "GET" || method == "HEAD" || method == "OPTIONS" {
        return Capability::Read;
    }
    if path.ends_with("/run")
        || path.ends_with("/events")
        || path.contains("/streams/") && path.ends_with("/flush")
    {
        return Capability::Run;
    }
    Capability::Write
}

pub fn job_status_label(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Queued => "queued",
        JobStatus::Running => "running",
        JobStatus::Ok => "ok",
        JobStatus::Error => "error",
        JobStatus::Cancelled => "cancelled",
    }
}
