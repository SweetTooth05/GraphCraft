//! GraphCraft entry point: desktop app, MCP server, and headless tools.

mod app;
mod icons;
mod paint;
mod ui;

use graphcraft_core::workspace::Workspace;
use graphcraft_mcp::{Server, transport};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("mcp") => cmd_mcp(&args[1..]),
        Some("serve") => cmd_serve(&args[1..]),
        Some("studio") => cmd_studio(&args[1..]),
        Some("render") => cmd_render(&args[1..]),
        Some("demo") => cmd_demo(&args[1..]),
        Some("tools") => cmd_tools(),
        Some("call") => cmd_call(&args[1..]),
        Some("help") | Some("--help") | Some("-h") => print_help(),
        Some("--version") | Some("-V") => println!("graphcraft {}", env!("CARGO_PKG_VERSION")),
        _ => run_gui(&args),
    }
}

fn print_help() {
    println!(
        "GraphCraft {}\n\n\
         USAGE\n  graphcraft [--project FILE] [--no-mcp]     open the desktop app\n  \
         graphcraft mcp [--project FILE]               MCP server on stdio\n  \
         graphcraft serve [--port N] [--project FILE]  MCP over TCP + HTTP, headless\n  \
         graphcraft studio [--root DIR] [--port N] [--open]\n                                                OIDC/RBAC platform: lakehouse, streams, pipelines, jobs, plugins, agent\n  \
         graphcraft render --out FILE [--visual ID]    render a PNG/JSON from a project\n  \
         graphcraft demo --out FILE                    write the demo workspace JSON\n  \
         graphcraft tools                              print the MCP tool schema\n  \
         graphcraft call TOOL [JSON] [--project F] [--save F] [--png F]\n                                                run one tool headlessly\n\n\
         The desktop app also serves MCP at 127.0.0.1:8787 (TCP) and :8788 (HTTP).",
        env!("CARGO_PKG_VERSION")
    );
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn load_project(args: &[String]) -> Workspace {
    match flag(args, "--project") {
        Some(p) => match Workspace::load(&PathBuf::from(&p)) {
            Ok(ws) => ws,
            Err(e) => {
                eprintln!("graphcraft: {e}");
                std::process::exit(1);
            }
        },
        None => Workspace::demo(),
    }
}

fn run_gui(args: &[String]) {
    let ws = Arc::new(Mutex::new(load_project(args)));
    let mut tcp = String::new();
    let mut http = String::new();
    if !args.iter().any(|a| a == "--no-mcp") {
        let server = Server::with_notifier(ws.clone(), Arc::new(|| {}));
        match transport::serve_tcp(server.clone(), "127.0.0.1:8787") {
            Ok(addr) => tcp = addr.to_string(),
            Err(e) => eprintln!("graphcraft: TCP MCP unavailable: {e}"),
        }
        match transport::serve_http(server, "127.0.0.1:8788") {
            Ok(addr) => http = addr.to_string(),
            Err(e) => eprintln!("graphcraft: HTTP MCP unavailable: {e}"),
        }
    }
    if !tcp.is_empty() {
        eprintln!("GraphCraft MCP: tcp {tcp} Â· http {http} (POST /mcp)");
    }
    let copilot = args.iter().any(|a| a == "--copilot");
    let selected = flag(args, "--select");
    gpui::Application::new().run(move |cx| {
        app::open_window(
            ws.clone(),
            tcp.clone(),
            http.clone(),
            copilot,
            selected.clone(),
            cx,
        );
        cx.on_window_closed(|cx| cx.quit()).detach();
    });
}

fn cmd_mcp(args: &[String]) {
    let ws = load_project(args);
    eprintln!(
        "graphcraft mcp: ready on stdio ({} visuals)",
        ws.dashboard.visuals.len()
    );
    if let Err(e) = transport::serve_stdio(Server::new(ws)) {
        eprintln!("graphcraft: stdio closed: {e}");
    }
}

fn cmd_serve(args: &[String]) {
    let ws = load_project(args);
    let port = flag(args, "--port")
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(8787);
    let server = Server::new(ws);
    match transport::serve_tcp(server.clone(), &format!("127.0.0.1:{port}")) {
        Ok(addr) => eprintln!("graphcraft: TCP MCP on {addr}"),
        Err(e) => {
            eprintln!("graphcraft: {e}");
            std::process::exit(1);
        }
    }
    match transport::serve_http(server, &format!("127.0.0.1:{}", port + 1)) {
        Ok(addr) => eprintln!("graphcraft: HTTP MCP on http://{addr}/mcp"),
        Err(e) => eprintln!("graphcraft: HTTP unavailable: {e}"),
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

fn cmd_studio(args: &[String]) {
    let root = flag(args, "--root").unwrap_or_else(|| "graphcraft-workspace".into());
    let host = flag(args, "--host").unwrap_or_else(|| "127.0.0.1".into());
    let port = flag(args, "--port")
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(8790);
    let open = args.iter().any(|a| a == "--open");
    if open {
        let url = format!("http://{host}:{port}");
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(600));
            #[cfg(target_os = "windows")]
            let _ = std::process::Command::new("cmd").args(["/C", "start", "", &url]).spawn();
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&url).spawn();
            #[cfg(all(unix, not(target_os = "macos")))]
            let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
        });
    }
    let options = graphcraft_studio::ServeOptions {
        root: PathBuf::from(root),
        host,
        port,
    };
    if let Err(e) = graphcraft_studio::serve(options) {
        eprintln!("graphcraft studio: {e}");
        std::process::exit(1);
    }
}

fn cmd_render(args: &[String]) {
    let ws = load_project(args);
    let out = flag(args, "--out").unwrap_or_else(|| "graphcraft.png".into());
    let path = PathBuf::from(&out);
    let scale: f32 = flag(args, "--scale")
        .and_then(|s| s.parse().ok())
        .unwrap_or(2.0);
    let is_svg = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("svg"))
        .unwrap_or(false);
    let scene = match flag(args, "--visual") {
        Some(id) => {
            let v = ws.dashboard.get(&id).unwrap_or_else(|| {
                eprintln!("graphcraft: no visual {id}");
                std::process::exit(1)
            });
            ws.visual_scene(&id, v.w, v.h).unwrap_or_else(|e| {
                eprintln!("graphcraft: {e}");
                std::process::exit(1)
            })
        }
        None => ws.scene(ws.dashboard.canvas_width, ws.dashboard.canvas_height),
    };
    let written = if is_svg {
        graphcraft_core::raster::write_svg(&scene, &path)
    } else {
        graphcraft_core::raster::write_png(&scene, &path, scale)
    };
    match written {
        Ok(p) => println!("{p}"),
        Err(e) => {
            eprintln!("graphcraft: {e}");
            std::process::exit(1);
        }
    }
}

fn cmd_demo(args: &[String]) {
    let out = flag(args, "--out").unwrap_or_else(|| "graphcraft-demo.json".into());
    let mut ws = Workspace::demo();
    match ws.save(&PathBuf::from(&out)) {
        Ok(()) => {
            let findings = ws.audit();
            println!("{out}");
            println!(
                "{} visuals, {} findings",
                ws.dashboard.visuals.len(),
                findings.len()
            );
        }
        Err(e) => {
            eprintln!("graphcraft: {e}");
            std::process::exit(1);
        }
    }
}

/// `graphcraft call graphcraft_evaluate_dax '{"expression":"[Total Sales]"}'`
fn cmd_call(args: &[String]) {
    let Some(tool) = args.first() else {
        eprintln!("graphcraft call: missing tool name");
        std::process::exit(2);
    };
    let json = args
        .get(1)
        .filter(|a| !a.starts_with("--"))
        .map(|s| s.as_str())
        .unwrap_or("{}");
    let input: serde_json::Value = serde_json::from_str(json).unwrap_or_else(|e| {
        eprintln!("graphcraft call: invalid JSON arguments: {e}");
        std::process::exit(2)
    });
    let mut ws = load_project(args);
    match graphcraft_core::tools::call(&mut ws, tool, &input, "agent") {
        Ok(out) => {
            println!("{}", out.text);
            if let Some(path) = flag(args, "--png") {
                if let Some(png) = &out.png {
                    if let Err(e) = std::fs::write(&path, png) {
                        eprintln!("graphcraft: write {path}: {e}");
                    }
                }
            }
            if let Some(path) = flag(args, "--save") {
                if let Err(e) = ws.save(&PathBuf::from(&path)) {
                    eprintln!("graphcraft: {e}");
                    std::process::exit(1);
                }
            }
        }
        Err(e) => {
            eprintln!("graphcraft: {e}");
            std::process::exit(1);
        }
    }
}

fn cmd_tools() {
    println!(
        "{}",
        serde_json::to_string_pretty(&graphcraft_core::tools::schema_manifest())
            .unwrap_or_default()
    );
}
