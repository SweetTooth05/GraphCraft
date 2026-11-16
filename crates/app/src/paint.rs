//! Paint a `graphcraft_core::Scene` with GPUI.
//!
//! The scene is the contract: the same items become SVG on export and GPUI
//! quads/paths on screen, so what an agent renders is what the user sees.

use gpui::{
    App, Bounds, Font, FontWeight, Hsla, PathBuilder, Pixels, Point, Rgba, SharedString, TextRun,
    Window, point, px, quad, size,
};
use graphcraft_core::scene::{Anchor, Item, Scene, VAnchor};
use graphcraft_core::theme::parse_hex;

/// Scale factor and offset live in pixels so callers can zoom-to-fit.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub origin: Point<Pixels>,
    pub scale: f32,
}

impl View {
    pub fn new(origin: Point<Pixels>, scale: f32) -> Self {
        Self { origin, scale }
    }
    pub fn p(&self, x: f32, y: f32) -> Point<Pixels> {
        point(
            self.origin.x + px(x * self.scale),
            self.origin.y + px(y * self.scale),
        )
    }
    pub fn s(&self, v: f32) -> Pixels {
        px(v * self.scale)
    }
}

pub fn color(hex: &str) -> Rgba {
    if hex == "none" || hex.is_empty() {
        return gpui::rgba(0x00000000);
    }
    match parse_hex(hex) {
        Some((r, g, b)) => gpui::rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32),
        None => gpui::rgba(0x00000000),
    }
}

fn with_alpha(hex: &str, opacity: f32) -> Rgba {
    let c = color(hex);
    if opacity >= 0.999 {
        return c;
    }
    if opacity <= 0.001 {
        return gpui::rgba(0x00000000);
    }
    let a = (opacity.clamp(0.0, 1.0) * 255.0) as u32;
    gpui::rgba(
        ((c.r * 255.0) as u32) << 24
            | ((c.g * 255.0) as u32) << 16
            | ((c.b * 255.0) as u32) << 8
            | a,
    )
}

pub fn paint_scene(scene: &Scene, view: View, window: &mut Window, cx: &mut App) {
    if scene.background != "none" {
        window.paint_quad(quad(
            Bounds::new(view.origin, size(view.s(scene.width), view.s(scene.height))),
            px(0.),
            color(&scene.background),
            px(0.),
            gpui::transparent_black(),
            Default::default(),
        ));
    }
    for item in &scene.items {
        paint_item(item, scene, view, window, cx);
    }
}

fn paint_item(item: &Item, scene: &Scene, view: View, window: &mut Window, cx: &mut App) {
    match item {
        Item::Rect {
            rect,
            fill,
            stroke,
            stroke_width,
            radius,
            opacity,
        } => {
            let bg = fill
                .as_deref()
                .map(|c| with_alpha(c, *opacity))
                .unwrap_or_else(|| gpui::rgba(0x00000000));
            let border: Hsla = match stroke.as_deref() {
                Some(s) if *stroke_width > 0.0 => Hsla::from(with_alpha(s, *opacity)),
                _ => gpui::transparent_black(),
            };
            window.paint_quad(quad(
                Bounds::new(view.p(rect.x, rect.y), size(view.s(rect.w), view.s(rect.h))),
                view.s(*radius),
                bg,
                view.s(*stroke_width),
                border,
                Default::default(),
            ));
        }
        Item::Line {
            points,
            stroke,
            width,
            dash,
            opacity,
        } => {
            if points.len() < 2 {
                return;
            }
            let mut builder = PathBuilder::stroke(view.s(*width));
            if let Some((a, b)) = dash {
                builder = builder.dash_array(&[view.s(*a), view.s(*b)]);
            }
            let p0 = view.p(points[0].x, points[0].y);
            builder.move_to(p0);
            for p in &points[1..] {
                builder.line_to(view.p(p.x, p.y));
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, with_alpha(stroke, *opacity));
            }
        }
        Item::Poly {
            points,
            fill,
            stroke,
            stroke_width,
            opacity,
        } => {
            if points.len() < 3 {
                return;
            }
            let mut builder = PathBuilder::fill();
            builder.move_to(view.p(points[0].x, points[0].y));
            for p in &points[1..] {
                builder.line_to(view.p(p.x, p.y));
            }
            builder.close();
            if let Ok(path) = builder.build() {
                if let Some(f) = fill {
                    window.paint_path(path, with_alpha(f, *opacity));
                }
            }
            if let (Some(s), w) = (stroke.as_deref(), *stroke_width) {
                if w > 0.0 {
                    let mut b = PathBuilder::stroke(view.s(w));
                    b.move_to(view.p(points[0].x, points[0].y));
                    for p in &points[1..] {
                        b.line_to(view.p(p.x, p.y));
                    }
                    b.close();
                    if let Ok(p) = b.build() {
                        window.paint_path(p, with_alpha(s, *opacity));
                    }
                }
            }
        }
        Item::Arc {
            cx: ax,
            cy,
            r,
            inner_r,
            start_deg,
            end_deg,
            fill,
            opacity,
        } => {
            let center = view.p(*ax, *cy);
            let start = start_deg.to_radians();
            let end = end_deg.to_radians();
            let start_pt = view.p(*ax + *r * start.cos(), *cy + *r * start.sin());
            let end_pt = view.p(*ax + *r * end.cos(), *cy + *r * end.sin());
            let mut builder = PathBuilder::fill();
            builder.move_to(center);
            builder.line_to(start_pt);
            builder.arc_to(
                point(view.s(*r), view.s(*r)),
                px(0.),
                (end_deg - start_deg).abs() > 180.0,
                true,
                end_pt,
            );
            builder.close();
            if let Ok(path) = builder.build() {
                window.paint_path(path, with_alpha(fill, *opacity));
            }
            if *inner_r > 0.0 {
                let hole = Bounds::new(
                    view.p(*ax - *inner_r, *cy - *inner_r),
                    size(view.s(*inner_r * 2.0), view.s(*inner_r * 2.0)),
                );
                window.paint_quad(quad(
                    hole,
                    view.s(*inner_r),
                    color(&scene.background),
                    px(0.),
                    gpui::transparent_black(),
                    Default::default(),
                ));
            }
        }
        Item::Circle {
            cx,
            cy,
            r,
            fill,
            stroke,
            stroke_width,
            opacity,
        } => {
            let border: Hsla = match stroke.as_deref() {
                Some(s) if *stroke_width > 0.0 => Hsla::from(with_alpha(s, *opacity)),
                _ => gpui::transparent_black(),
            };
            window.paint_quad(quad(
                Bounds::new(
                    view.p(*cx - *r, *cy - *r),
                    size(view.s(*r * 2.0), view.s(*r * 2.0)),
                ),
                view.s(*r),
                with_alpha(fill, *opacity),
                view.s(*stroke_width),
                border,
                Default::default(),
            ));
        }
        Item::Text {
            x,
            y,
            text,
            size: font_size,
            color: fill,
            anchor,
            vanchor,
            bold,
            opacity,
        } => {
            if text.is_empty() {
                return;
            }
            let size = *font_size * view.scale;
            if size < 4.0 {
                return;
            }
            let font = Font {
                family: SharedString::from("Segoe UI"),
                weight: if *bold {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                },
                features: Default::default(),
                fallbacks: None,
                style: Default::default(),
            };
            let run = TextRun {
                len: text.len(),
                font,
                color: Hsla::from(with_alpha(fill, *opacity)),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                SharedString::from(text.clone()),
                px(size),
                std::slice::from_ref(&run),
                None,
            );
            let width = f32::from(line.width);
            let p = view.p(*x, *y);
            let ox = match anchor {
                Anchor::Start => f32::from(p.x),
                Anchor::Middle => f32::from(p.x) - width / 2.0,
                Anchor::End => f32::from(p.x) - width,
            };
            let lh = size * 1.28;
            let oy = match vanchor {
                VAnchor::Top => f32::from(p.y),
                VAnchor::Middle => f32::from(p.y) - lh / 2.0,
                VAnchor::Bottom => f32::from(p.y) - lh,
            };
            let _ = line.paint(point(px(ox), px(oy)), px(lh), window, cx);
        }
    }
}
