//! SVG and PNG export.
//!
//! Agents cannot look at a window, so every visual can be rendered to a PNG
//! from the very same scene the GPU paints. That is the agent's "eyes".

use crate::scene::Scene;
use std::path::Path;

pub fn scene_to_svg(scene: &Scene) -> String {
    scene.to_svg()
}

pub fn scene_to_png(scene: &Scene, scale: f32) -> Result<Vec<u8>, String> {
    let svg = scene.to_svg();
    svg_to_png(&svg, scale)
}

pub fn svg_to_png(svg: &str, scale: f32) -> Result<Vec<u8>, String> {
    let mut opt = usvg::Options::default();
    opt.font_family = "Segoe UI".into();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(svg, &opt).map_err(|e| format!("parse svg: {e}"))?;
    let size = tree.size();
    let scale = scale.clamp(0.25, 4.0);
    let w = (size.width() * scale).round().max(1.0) as u32;
    let h = (size.height() * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("could not allocate pixmap")?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().map_err(|e| format!("encode png: {e}"))
}

pub fn write_png(scene: &Scene, path: &Path, scale: f32) -> Result<String, String> {
    let bytes = scene_to_png(scene, scale)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path.to_string_lossy().to_string())
}

pub fn write_svg(scene: &Scene, path: &Path) -> Result<String, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, scene.to_svg()).map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Item, Rect};

    #[test]
    fn renders_png() {
        let mut s = Scene::new(240.0, 120.0, "#ffffff");
        s.push(Item::rect(Rect::new(20.0, 20.0, 100.0, 60.0), "#118DFF"));
        s.push(Item::text(
            30.0,
            50.0,
            "Revenue",
            14.0,
            "#252423",
            crate::scene::Anchor::Start,
        ));
        let png = scene_to_png(&s, 2.0).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        assert!(png.len() > 500);
    }
}
