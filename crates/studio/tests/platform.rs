//! Platform-level checks: local identity, workspace isolation, RBAC, durable
//! jobs, audit, plugin registry and backups.

use graphcraft_auth::{Identity, Role};
use graphcraft_studio::http::Request;
use graphcraft_studio::platform::{Capability, Platform};
use std::collections::BTreeMap;

fn req(cookies: &[(&str, &str)], headers: &[(&str, &str)]) -> Request {
    Request {
        method: "GET".into(),
        path: "/api/auth/me".into(),
        query: BTreeMap::new(),
        headers: headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        cookies: cookies
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        body: Vec::new(),
    }
}

fn identity(email: &str) -> Identity {
    Identity {
        subject: email.into(),
        email: email.into(),
        name: email.split('@').next().unwrap_or(email).into(),
        picture: None,
        groups: vec![],
        provider: "test".into(),
        claims: serde_json::json!({}),
    }
}

#[test]
fn local_platform_isolates_workspaces_and_authorizes_roles() {
    let dir = tempfile::tempdir().unwrap();
    let platform = Platform::open(dir.path()).unwrap();

    let local = platform.local_session().unwrap();
    let access = platform
        .access(local, &req(&[], &[]))
        .expect("local access");
    assert_eq!(access.workspace, "contoso");
    assert!(access.admin);
    assert!(access.allows(Capability::Write));

    let finance = platform
        .add_workspace("finance", "Finance", &access.session.identity)
        .unwrap();
    assert_eq!(finance.id, "finance");
    assert!(
        platform
            .studio("finance")
            .unwrap()
            .lake
            .table_exists("sales", "sales")
    );

    {
        let mut config = platform.config.lock().unwrap();
        config
            .memberships
            .push(graphcraft_studio::platform::Membership {
                subject: "editor@example.com".into(),
                email: "editor@example.com".into(),
                name: "Editor".into(),
                workspace: "finance".into(),
                role: "editor".into(),
                source: "test".into(),
            });
        config.auth.mode = "oidc".into();
        config.auth.providers.push(graphcraft_auth::Provider {
            id: "test".into(),
            label: "Test".into(),
            kind: graphcraft_auth::ProviderKind::Oidc,
            issuer: "https://id.example.test".into(),
            client_id: "client".into(),
            client_secret_env: None,
            scopes: vec!["openid".into()],
            admin_group: None,
            editor_group: None,
        });
    }
    platform.save_config().unwrap();
    let editor = identity("editor@example.com");
    assert_eq!(platform.role(&editor, "finance"), Role::Editor);
    assert_eq!(platform.role(&editor, "contoso"), Role::Viewer);
    let session = platform.auth.create_session(editor, 60);
    let editor_access = platform
        .access(session, &req(&[], &[("x-graphcraft-workspace", "finance")]))
        .unwrap();
    assert!(editor_access.allows(Capability::Write));
    assert!(!editor_access.allows(Capability::Admin));
    // A non-member cannot select contoso through a header.
    assert!(
        platform
            .access(
                platform.auth.create_session(
                    Identity {
                        subject: "nobody@example.com".into(),
                        email: "nobody@example.com".into(),
                        name: "Nobody".into(),
                        picture: None,
                        groups: vec![],
                        provider: "test".into(),
                        claims: serde_json::json!({}),
                    },
                    60,
                ),
                &req(&[], &[("x-graphcraft-workspace", "finance")]),
            )
            .is_err()
    );
}

#[test]
fn durable_jobs_run_and_audit_records_the_actor() {
    let dir = tempfile::tempdir().unwrap();
    let platform = Platform::open(dir.path()).unwrap();
    let studio = platform.studio("contoso").unwrap();
    let pipeline = studio.pipelines.list().unwrap()[0].clone();
    let job = platform
        .jobs
        .enqueue(
            "contoso",
            "pipeline_run",
            serde_json::json!({ "pipeline_id": pipeline.id }),
            "test@example.com",
        )
        .unwrap();
    let mut done = None;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let current = platform.jobs.get(&job.id).unwrap();
        if current.status == graphcraft_jobs::JobStatus::Ok
            || current.status == graphcraft_jobs::JobStatus::Error
        {
            done = Some(current);
            break;
        }
    }
    let done = done.expect("job did not finish");
    assert_eq!(
        done.status,
        graphcraft_jobs::JobStatus::Ok,
        "{:?}",
        done.error
    );
    assert_eq!(done.result.unwrap()["status"], "ok");

    let events = platform.audit.list("contoso", 50);
    assert!(events.iter().any(|e| e.action == "job.pipeline_run.ok"));
}

#[test]
fn plugin_scaffold_install_and_backup_paths_work() {
    let dir = tempfile::tempdir().unwrap();
    let platform = Platform::open(dir.path()).unwrap();
    let staged = platform
        .scaffold_plugin("echo_demo", graphcraft_plugins::PluginKind::Tool)
        .unwrap();
    assert!(staged.join("manifest.json").exists());
    let installed = platform.plugins.install(&staged).unwrap();
    assert_eq!(installed.manifest.id, "echo_demo");
    assert!(platform.plugins.get("echo_demo").is_some());
    let backup = platform.backup("contoso").unwrap();
    assert!(backup.join("warehouse").exists());
}
