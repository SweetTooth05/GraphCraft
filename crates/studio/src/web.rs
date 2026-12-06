//! Embedded Studio web app. Assets are compiled into the binary; set
//! `GRAPH CRAFT_WEB_DIR` to serve a directory during UI development.

use crate::http::Reply;

fn asset(name: &str, embedded: &'static str) -> String {
    if let Ok(dir) = std::env::var("GRAPHCRAFT_WEB_DIR") {
        if let Ok(text) = std::fs::read_to_string(std::path::Path::new(&dir).join(name)) {
            return text;
        }
    }
    embedded.to_string()
}

pub fn index() -> Reply {
    Reply::html(asset("index.html", include_str!("../web/index.html")))
}

pub fn css() -> String {
    asset("app.css", include_str!("../web/app.css"))
}

pub fn js() -> String {
    asset("app.js", include_str!("../web/app.js"))
}

pub fn icons() -> String {
    asset("icons.js", include_str!("../web/icons.js"))
}
