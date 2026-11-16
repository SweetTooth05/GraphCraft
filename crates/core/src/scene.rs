//! A tiny retained scene graph.
//!
//! One scene is produced per visual and is completely renderer independent:
//! the GPUI painter walks it with `paint_quad` / `paint_path` / shaped text,
//! the exporter turns it into SVG, and `raster` turns that SVG into a PNG for
//! agents that cannot see the window. Deterministic output means an agent's
//! snapshot and the human's screen agree.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.x + self.w && p.y >= self.y && p.y <= self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn shrink(&self, by: f32) -> Rect {
        Rect::new(
            self.x + by,
            self.y + by,
            (self.w - by * 2.0).max(0.0),
            (self.h - by * 2.0).max(0.0),
        )
    }
    pub fn inset(&self, l: f32, t: f32, r: f32, b: f32) -> Rect {
        Rect::new(
            self.x + l,
            self.y + t,
            (self.w - l - r).max(0.0),
            (self.h - t - b).max(0.0),
        )
    }
    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VAnchor {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    Rect {
        rect: Rect,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        radius: f32,
        #[serde(default)]
        opacity: f32,
    },
    Line {
        points: Vec<Point>,
        stroke: String,
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dash: Option<(f32, f32)>,
        #[serde(default)]
        opacity: f32,
    },
    Poly {
        points: Vec<Point>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        opacity: f32,
    },
    Arc {
        cx: f32,
        cy: f32,
        r: f32,
        inner_r: f32,
        start_deg: f32,
        end_deg: f32,
        fill: String,
        #[serde(default)]
        opacity: f32,
    },
    Circle {
        cx: f32,
        cy: f32,
        r: f32,
        fill: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        opacity: f32,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        color: String,
        #[serde(default = "anchor_start")]
        anchor: Anchor,
        #[serde(default = "vanchor_middle")]
        vanchor: VAnchor,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        opacity: f32,
    },
}

fn anchor_start() -> Anchor {
    Anchor::Start
}
fn vanchor_middle() -> VAnchor {
    VAnchor::Middle
}

impl Item {
    pub fn text(
        x: f32,
        y: f32,
        text: impl Into<String>,
        size: f32,
        color: impl Into<String>,
        anchor: Anchor,
    ) -> Item {
        Item::Text {
            x,
            y,
            text: text.into(),
            size,
            color: color.into(),
            anchor,
            vanchor: VAnchor::Middle,
            bold: false,
            opacity: 1.0,
        }
    }

    pub fn text_bold(
        x: f32,
        y: f32,
        text: impl Into<String>,
        size: f32,
        color: impl Into<String>,
        anchor: Anchor,
    ) -> Item {
        match Item::text(x, y, text, size, color, anchor) {
            Item::Text {
                x,
                y,
                text,
                size,
                color,
                anchor,
                vanchor,
                opacity,
                ..
            } => Item::Text {
                x,
                y,
                text,
                size,
                color,
                anchor,
                vanchor,
                bold: true,
                opacity,
            },
            other => other,
        }
    }

    pub fn rect(rect: Rect, fill: impl Into<String>) -> Item {
        Item::Rect {
            rect,
            fill: Some(fill.into()),
            stroke: None,
            stroke_width: 0.0,
            radius: 0.0,
            opacity: 1.0,
        }
    }

    pub fn line(points: Vec<Point>, stroke: impl Into<String>, width: f32) -> Item {
        Item::Line {
            points,
            stroke: stroke.into(),
            width,
            dash: None,
            opacity: 1.0,
        }
    }

    pub fn poly(points: Vec<Point>, fill: impl Into<String>) -> Item {
        Item::Poly {
            points,
            fill: Some(fill.into()),
            stroke: None,
            stroke_width: 0.0,
            opacity: 1.0,
        }
    }

    pub fn circle(cx: f32, cy: f32, r: f32, fill: impl Into<String>) -> Item {
        Item::Circle {
            cx,
            cy,
            r,
            fill: fill.into(),
            stroke: None,
            stroke_width: 0.0,
            opacity: 1.0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Hit {
    pub rect: Rect,
    pub visual_id: String,
    pub category: Option<String>,
    pub series: Option<String>,
    pub value: Option<f64>,
    pub label: Option<String>,
    pub extra: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub background: String,
    pub items: Vec<Item>,
    #[serde(default)]
    pub hits: Vec<Hit>,
    #[serde(default)]
    pub text_color: String,
    #[serde(default)]
    pub muted_color: String,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            background: "#ffffff".into(),
            items: vec![],
            hits: vec![],
            text_color: "#252423".into(),
            muted_color: "#605E5C".into(),
        }
    }
}

impl Scene {
    pub fn new(width: f32, height: f32, background: impl Into<String>) -> Self {
        Self {
            width,
            height,
            background: background.into(),
            ..Default::default()
        }
    }

    pub fn push(&mut self, item: Item) {
        self.items.push(item);
    }

    pub fn hit_at(&self, p: Point) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.rect.contains(p))
    }

    pub fn to_svg(&self) -> String {
        let mut s = String::with_capacity(self.items.len() * 96 + 256);
        s.push_str(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="Segoe UI, Inter, system-ui, sans-serif">"#,
            w = fmt_num(self.width),
            h = fmt_num(self.height)
        ));
        s.push_str(&format!(
            r#"<rect x="0" y="0" width="{w}" height="{h}" fill="{}"/>"#,
            escape(&self.background),
            w = fmt_num(self.width),
            h = fmt_num(self.height)
        ));
        for item in &self.items {
            match item {
                Item::Rect {
                    rect,
                    fill,
                    stroke,
                    stroke_width,
                    radius,
                    opacity,
                } => {
                    s.push_str(&format!(
                        r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="{}""#,
                        fmt_num(rect.x),
                        fmt_num(rect.y),
                        fmt_num(rect.w),
                        fmt_num(rect.h),
                        fmt_num(*radius),
                        fill.clone().unwrap_or_else(|| "none".into())
                    ));
                    s.push_str(&paint_stroke(stroke, *stroke_width));
                    s.push_str(&paint_opacity(*opacity));
                    s.push_str("/>");
                }
                Item::Line {
                    points,
                    stroke,
                    width,
                    dash,
                    opacity,
                } => {
                    if points.len() < 2 {
                        continue;
                    }
                    s.push_str(&format!(
                        r#"<polyline points="{}" fill="none" stroke="{}" stroke-width="{}" stroke-linejoin="round" stroke-linecap="round""#,
                        points_str(points),
                        escape(stroke),
                        fmt_num(*width)
                    ));
                    if let Some((a, b)) = dash {
                        s.push_str(&format!(
                            r#" stroke-dasharray="{},{}""#,
                            fmt_num(*a),
                            fmt_num(*b)
                        ));
                    }
                    s.push_str(&paint_opacity(*opacity));
                    s.push_str("/>");
                }
                Item::Poly {
                    points,
                    fill,
                    stroke,
                    stroke_width,
                    opacity,
                } => {
                    if points.len() < 3 {
                        continue;
                    }
                    s.push_str(&format!(
                        r#"<polygon points="{}" fill="{}""#,
                        points_str(points),
                        fill.clone().unwrap_or_else(|| "none".into())
                    ));
                    s.push_str(&paint_stroke(stroke, *stroke_width));
                    s.push_str(&paint_opacity(*opacity));
                    s.push_str("/>");
                }
                Item::Arc {
                    cx,
                    cy,
                    r,
                    inner_r,
                    start_deg,
                    end_deg,
                    fill,
                    opacity,
                } => {
                    s.push_str(&format!(
                        r#"<path d="{}" fill="{}""#,
                        arc_path(*cx, *cy, *r, *inner_r, *start_deg, *end_deg),
                        escape(fill)
                    ));
                    s.push_str(&paint_opacity(*opacity));
                    s.push_str("/>");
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
                    s.push_str(&format!(
                        r#"<circle cx="{}" cy="{}" r="{}" fill="{}""#,
                        fmt_num(*cx),
                        fmt_num(*cy),
                        fmt_num(*r),
                        escape(fill)
                    ));
                    s.push_str(&paint_stroke(stroke, *stroke_width));
                    s.push_str(&paint_opacity(*opacity));
                    s.push_str("/>");
                }
                Item::Text {
                    x,
                    y,
                    text,
                    size,
                    color,
                    anchor,
                    vanchor,
                    bold,
                    opacity,
                } => {
                    let anchor = match anchor {
                        Anchor::Start => "start",
                        Anchor::Middle => "middle",
                        Anchor::End => "end",
                    };
                    let baseline = match vanchor {
                        VAnchor::Top => "hanging",
                        VAnchor::Middle => "central",
                        VAnchor::Bottom => "auto",
                    };
                    s.push_str(&format!(
                        r#"<text x="{}" y="{}" font-size="{}" fill="{}" text-anchor="{}" dominant-baseline="{}"{}"#,
                        fmt_num(*x),
                        fmt_num(*y),
                        fmt_num(*size),
                        escape(color),
                        anchor,
                        baseline,
                        if *bold {
                            r#" font-weight="600""#
                        } else {
                            ""
                        }
                    ));
                    s.push_str(&paint_opacity(*opacity));
                    s.push('>');
                    s.push_str(&escape(text));
                    s.push_str("</text>");
                }
            }
        }
        s.push_str("</svg>");
        s
    }
}

fn paint_stroke(stroke: &Option<String>, width: f32) -> String {
    match stroke {
        Some(c) if width > 0.0 => format!(
            r#" stroke="{}" stroke-width="{}""#,
            escape(c),
            fmt_num(width)
        ),
        _ => String::new(),
    }
}

fn paint_opacity(opacity: f32) -> String {
    if opacity > 0.0 && opacity < 0.999 {
        format!(r#" opacity="{}""#, fmt_num(opacity))
    } else {
        String::new()
    }
}

fn points_str(points: &[Point]) -> String {
    points
        .iter()
        .map(|p| format!("{},{}", fmt_num(p.x), fmt_num(p.y)))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn arc_path(cx: f32, cy: f32, r: f32, inner_r: f32, start_deg: f32, end_deg: f32) -> String {
    let span = (end_deg - start_deg).abs().min(360.0);
    if span <= 0.001 {
        return String::new();
    }
    let start = start_deg.to_radians();
    let end = end_deg.to_radians();
    let large = if span > 180.0 { 1 } else { 0 };
    let p0 = (cx + r * start.cos(), cy + r * start.sin());
    let p1 = (cx + r * end.cos(), cy + r * end.sin());
    if inner_r <= 0.0 {
        format!(
            "M {} {} L {} {} A {} {} 0 {} 1 {} {} Z",
            fmt_num(cx),
            fmt_num(cy),
            fmt_num(p0.0),
            fmt_num(p0.1),
            fmt_num(r),
            fmt_num(r),
            large,
            fmt_num(p1.0),
            fmt_num(p1.1)
        )
    } else {
        let i0 = (cx + inner_r * start.cos(), cy + inner_r * start.sin());
        let i1 = (cx + inner_r * end.cos(), cy + inner_r * end.sin());
        format!(
            "M {} {} A {} {} 0 {} 1 {} {} L {} {} A {} {} 0 {} 0 {} {} Z",
            fmt_num(p0.0),
            fmt_num(p0.1),
            fmt_num(r),
            fmt_num(r),
            large,
            fmt_num(p1.0),
            fmt_num(p1.1),
            fmt_num(i1.0),
            fmt_num(i1.1),
            fmt_num(inner_r),
            fmt_num(inner_r),
            large,
            fmt_num(i0.0),
            fmt_num(i0.1)
        )
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn fmt_num(v: f32) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_is_wellformed_and_escaped() {
        let mut scene = Scene::new(200.0, 100.0, "#fff");
        scene.push(Item::text(
            10.0,
            20.0,
            "A & B <x>",
            12.0,
            "#111",
            Anchor::Start,
        ));
        scene.push(Item::rect(Rect::new(0.0, 0.0, 10.0, 10.0), "#0f0"));
        let svg = scene.to_svg();
        assert!(svg.starts_with("<svg"));
        assert!(svg.ends_with("</svg>"));
        assert!(svg.contains("A &amp; B &lt;x&gt;"));
    }

    #[test]
    fn donut_path_has_two_arcs() {
        let d = arc_path(100.0, 100.0, 80.0, 40.0, 0.0, 90.0);
        assert_eq!(d.matches('A').count(), 2);
    }

    #[test]
    fn hit_testing_prefers_topmost() {
        let mut scene = Scene::new(100.0, 100.0, "#fff");
        scene.hits.push(Hit {
            rect: Rect::new(0.0, 0.0, 50.0, 50.0),
            visual_id: "a".into(),
            ..Default::default()
        });
        scene.hits.push(Hit {
            rect: Rect::new(10.0, 10.0, 20.0, 20.0),
            visual_id: "b".into(),
            ..Default::default()
        });
        assert_eq!(scene.hit_at(Point::new(15.0, 15.0)).unwrap().visual_id, "b");
    }
}
