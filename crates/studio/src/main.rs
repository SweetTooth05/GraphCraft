//! Headless GraphCraft Studio server. The desktop CLI (`graphcraft studio`)
//! starts the same server; this binary exists so the workspace can be deployed
//! without GPUI or any GUI libraries.

use graphcraft_studio::ServeOptions;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "graphcraft-studio {}\n\n\
             USAGE\n  graphcraft-studio [--root DIR] [--host 127.0.0.1] [--port 8790]\n\n\
             Serves the local lakehouse, streams, pipelines, reports and agent.\n\
             The default bind is loopback; put a reverse proxy with auth in front\n\
             before exposing it to a network.",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let root = flag("--root").unwrap_or_else(|| "graphcraft-workspace".into());
    let host = flag("--host").unwrap_or_else(|| "127.0.0.1".into());
    let port = flag("--port")
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(8790);
    if let Err(e) = graphcraft_studio::serve(ServeOptions {
        root: PathBuf::from(root),
        host: host.clone(),
        port,
    }) {
        eprintln!("graphcraft-studio: {e}");
        std::process::exit(1);
    }
    let _ = host;
}
