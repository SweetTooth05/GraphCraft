//! Vector icons for the ribbon, rail, panes and chart gallery.
//!
//! Everything is drawn from quads and paths at a 24x24 design size, so the
//! icons scale with the display and never depend on an icon font being
//! installed. Colours follow the Power BI palette (blue data ink, yellow
//! accents, charcoal chrome).

use gpui::{
    AnyElement, App, Bounds, Font, FontWeight, Hsla, PathBuilder, Pixels, Point, Rgba,
    SharedString, TextRun, Window, point, prelude::*, px, quad, size,
};
use graphcraft_core::visual::VisualKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Painter,
    Database,
    Excel,
    Dataverse,
    Server,
    EnterData,
    Transform,
    Refresh,
    Recent,
    NewVisual,
    Text,
    MoreVisuals,
    Measure,
    QuickMeasure,
    Sensitivity,
    Publish,
    Sparkle,
    Page,
    Image,
    Shapes,
    Button,
    Relationships,
    Sort,
    Interactions,
    Theme,
    Fit,
    Grid,
    Help,
    Save,
    Open,
    Export,
    Close,
    Plus,
    Minus,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    Eye,
    Report,
    DataView,
    ModelView,
    Filter,
    Search,
    ZoomIn,
    ZoomOut,
    Dot,
    Chart(VisualKind),
}

pub const BLUE: u32 = 0x118DFF;
pub const YELLOW: u32 = 0xF2C811;
pub const CHARCOAL: u32 = 0x252423;
pub const MUTED: u32 = 0x605E5C;
pub const GREEN: u32 = 0x1AAB40;
pub const ORANGE: u32 = 0xE66C37;

pub fn color(hex: u32) -> Rgba {
    gpui::rgb(hex)
}

pub fn icon(kind: Icon, size: f32, hex: u32) -> AnyElement {
    icon_colored(kind, size, color(hex))
}

pub fn icon_colored(kind: Icon, size: f32, tint: Rgba) -> AnyElement {
    gpui::canvas(
        move |_, _, _| {},
        move |bounds, _, window, cx| {
            let mut pen = Pen {
                window,
                cx,
                origin: bounds.origin,
                unit: size / 24.0,
                tint,
            };
            draw(&mut pen, kind);
        },
    )
    .w(px(size))
    .h(px(size))
    .flex_shrink_0()
    .into_any_element()
}

struct Pen<'a> {
    window: &'a mut Window,
    cx: &'a mut App,
    origin: Point<Pixels>,
    unit: f32,
    tint: Rgba,
}

impl<'a> Pen<'a> {
    fn p(&self, x: f32, y: f32) -> Point<Pixels> {
        point(
            self.origin.x + px(x * self.unit),
            self.origin.y + px(y * self.unit),
        )
    }

    fn bounds(&self, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(self.p(x, y), size(px(w * self.unit), px(h * self.unit)))
    }

    fn rrect_c(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        let b = self.bounds(x, y, w, h);
        self.window.paint_quad(quad(
            b,
            px(r * self.unit),
            c,
            px(0.),
            gpui::transparent_black(),
            Default::default(),
        ));
    }

    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let c = self.tint;
        self.rrect_c(x, y, w, h, r, c);
    }

    fn outline(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32) {
        let b = self.bounds(x, y, w, h);
        self.window.paint_quad(quad(
            b,
            px(r * self.unit),
            gpui::rgba(0x00000000),
            px(width * self.unit),
            Hsla::from(self.tint),
            Default::default(),
        ));
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32) {
        let c = self.tint;
        self.rrect_c(cx - r, cy - r, r * 2.0, r * 2.0, r, c);
    }

    fn circle_c(&mut self, cx: f32, cy: f32, r: f32, c: Rgba) {
        self.rrect_c(cx - r, cy - r, r * 2.0, r * 2.0, r, c);
    }

    fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32) {
        self.outline(cx - r, cy - r, r * 2.0, r * 2.0, r, width);
    }

    fn line(&mut self, pts: &[(f32, f32)], width: f32) {
        if pts.len() < 2 {
            return;
        }
        let c = self.tint;
        let mut b = PathBuilder::stroke(px(width * self.unit));
        b.move_to(self.p(pts[0].0, pts[0].1));
        for (x, y) in &pts[1..] {
            b.line_to(self.p(*x, *y));
        }
        if let Ok(path) = b.build() {
            self.window.paint_path(path, c);
        }
    }

    fn poly(&mut self, pts: &[(f32, f32)]) {
        if pts.len() < 3 {
            return;
        }
        let c = self.tint;
        let mut b = PathBuilder::fill();
        b.move_to(self.p(pts[0].0, pts[0].1));
        for (x, y) in &pts[1..] {
            b.line_to(self.p(*x, *y));
        }
        b.close();
        if let Ok(path) = b.build() {
            self.window.paint_path(path, c);
        }
    }

    fn glyph(&mut self, x: f32, y: f32, text: &str, size: f32) {
        let font = Font {
            family: SharedString::from("Segoe UI"),
            weight: FontWeight::SEMIBOLD,
            features: Default::default(),
            fallbacks: None,
            style: Default::default(),
        };
        let run = TextRun {
            len: text.len(),
            font,
            color: Hsla::from(self.tint),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.window.text_system().shape_line(
            SharedString::from(text.to_string()),
            px(size * self.unit),
            std::slice::from_ref(&run),
            None,
        );
        let p = self.p(x, y);
        let _ = line.paint(p, px(size * self.unit * 1.2), self.window, self.cx);
    }
}

fn draw(p: &mut Pen, icon: Icon) {
    let tint = p.tint;
    match icon {
        Icon::Undo => {
            p.line(&[(6.0, 9.0), (12.0, 9.0), (16.5, 11.0), (18.0, 15.0)], 1.6);
            p.poly(&[(6.0, 9.0), (10.0, 5.5), (10.0, 12.5)]);
        }
        Icon::Redo => {
            p.line(&[(18.0, 9.0), (12.0, 9.0), (7.5, 11.0), (6.0, 15.0)], 1.6);
            p.poly(&[(18.0, 9.0), (14.0, 5.5), (14.0, 12.5)]);
        }
        Icon::Paste => {
            p.outline(5.0, 4.0, 14.0, 17.0, 2.0, 1.4);
            p.rrect(8.5, 2.5, 7.0, 3.0, 1.0);
            p.line(&[(8.0, 9.0), (16.0, 9.0)], 1.2);
            p.line(&[(8.0, 13.0), (16.0, 13.0)], 1.2);
            p.line(&[(8.0, 17.0), (13.0, 17.0)], 1.2);
        }
        Icon::Cut => {
            p.line(&[(7.0, 4.0), (15.0, 15.0)], 1.6);
            p.line(&[(17.0, 4.0), (9.0, 15.0)], 1.6);
            p.ring(6.0, 18.0, 2.4, 1.4);
            p.ring(18.0, 18.0, 2.4, 1.4);
        }
        Icon::Copy => {
            p.outline(8.0, 3.0, 12.0, 15.0, 1.5, 1.4);
            p.rrect_c(4.0, 7.0, 12.0, 14.0, 1.5, gpui::rgb(0xFFFFFF));
            p.outline(4.0, 7.0, 12.0, 14.0, 1.5, 1.4);
        }
        Icon::Painter => {
            p.rrect(5.0, 3.0, 9.0, 13.0, 2.0);
            p.line(&[(9.5, 16.0), (9.5, 19.5)], 2.0);
            p.rrect_c(11.0, 5.0, 8.0, 3.0, 1.0, gpui::rgb(0xF2C811));
        }
        Icon::Database => {
            p.outline(4.0, 4.0, 16.0, 16.0, 3.0, 1.5);
            p.line(&[(4.0, 8.5), (20.0, 8.5)], 1.3);
            p.line(&[(4.0, 13.0), (20.0, 13.0)], 1.3);
            p.line(&[(4.0, 17.0), (20.0, 17.0)], 1.3);
        }
        Icon::Excel => {
            p.rrect_c(3.0, 3.0, 18.0, 18.0, 2.0, gpui::rgb(0x1AAB40));
            let white = gpui::rgb(0xFFFFFF);
            let mut b = PathBuilder::stroke(px(1.8 * p.unit));
            b.move_to(p.p(8.0, 8.0));
            b.line_to(p.p(16.0, 16.0));
            b.move_to(p.p(16.0, 8.0));
            b.line_to(p.p(8.0, 16.0));
            if let Ok(path) = b.build() {
                p.window.paint_path(path, white);
            }
        }
        Icon::Dataverse => {
            p.poly(&[(12.0, 2.5), (20.0, 7.0), (12.0, 11.5), (4.0, 7.0)]);
            p.rrect_c(4.0, 11.0, 16.0, 4.0, 1.0, gpui::rgb(0x744EC2));
            p.rrect_c(4.0, 16.0, 16.0, 4.0, 1.0, gpui::rgb(0x9B7AD6));
        }
        Icon::Server => {
            p.rrect(3.0, 3.0, 18.0, 5.0, 1.5);
            p.rrect(3.0, 9.5, 18.0, 5.0, 1.5);
            p.rrect(3.0, 16.0, 18.0, 5.0, 1.5);
        }
        Icon::EnterData => {
            p.outline(3.0, 4.0, 18.0, 16.0, 1.5, 1.4);
            p.line(&[(9.0, 4.0), (9.0, 20.0)], 1.2);
            p.line(&[(15.0, 4.0), (15.0, 20.0)], 1.2);
            p.line(&[(3.0, 9.5), (21.0, 9.5)], 1.2);
            p.line(&[(3.0, 15.0), (21.0, 15.0)], 1.2);
        }
        Icon::Transform => {
            p.poly(&[
                (4.0, 4.0),
                (20.0, 4.0),
                (14.0, 12.0),
                (14.0, 19.0),
                (10.0, 16.5),
                (10.0, 12.0),
            ]);
        }
        Icon::Refresh => {
            p.line(
                &[
                    (6.0, 8.0),
                    (12.0, 5.0),
                    (18.0, 8.0),
                    (18.0, 15.0),
                    (12.0, 19.0),
                    (6.0, 15.0),
                ],
                1.6,
            );
            p.poly(&[(18.0, 5.5), (19.5, 10.0), (15.0, 9.0)]);
        }
        Icon::Recent => {
            p.ring(12.0, 12.0, 8.5, 1.5);
            p.line(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)], 1.6);
        }
        Icon::NewVisual => {
            p.rrect(3.0, 10.0, 3.0, 10.0, 0.6);
            p.rrect(8.0, 6.0, 3.0, 14.0, 0.6);
            p.rrect(13.0, 3.0, 3.0, 17.0, 0.6);
            p.circle_c(19.0, 19.0, 4.0, gpui::rgb(0xF2C811));
            p.glyph(17.4, 15.2, "+", 6.0);
        }
        Icon::Text => {
            p.glyph(4.0, 2.0, "T", 20.0);
            p.line(&[(4.0, 21.0), (20.0, 21.0)], 1.2);
        }
        Icon::MoreVisuals => {
            p.circle(6.0, 12.0, 1.8);
            p.circle(12.0, 12.0, 1.8);
            p.circle(18.0, 12.0, 1.8);
        }
        Icon::Measure => {
            p.glyph(2.0, 5.0, "fx", 13.0);
            p.line(&[(4.0, 20.0), (20.0, 20.0)], 1.2);
        }
        Icon::QuickMeasure => {
            p.poly(&[
                (13.0, 2.0),
                (6.0, 13.0),
                (11.0, 13.0),
                (9.0, 22.0),
                (18.0, 10.0),
                (13.0, 10.0),
            ]);
        }
        Icon::Sensitivity => {
            p.poly(&[
                (12.0, 2.5),
                (20.0, 6.0),
                (20.0, 12.0),
                (12.0, 21.5),
                (4.0, 12.0),
                (4.0, 6.0),
            ]);
        }
        Icon::Publish => {
            p.line(&[(12.0, 16.0), (12.0, 4.0)], 1.8);
            p.poly(&[(12.0, 3.0), (7.0, 9.0), (17.0, 9.0)]);
            p.line(&[(4.0, 16.0), (4.0, 20.0), (20.0, 20.0), (20.0, 16.0)], 1.5);
        }
        Icon::Sparkle => {
            p.poly(&[
                (12.0, 2.0),
                (14.2, 9.8),
                (22.0, 12.0),
                (14.2, 14.2),
                (12.0, 22.0),
                (9.8, 14.2),
                (2.0, 12.0),
                (9.8, 9.8),
            ]);
            p.circle_c(19.0, 5.0, 1.6, gpui::rgb(0xF2C811));
        }
        Icon::Page => {
            p.outline(5.0, 2.5, 14.0, 19.0, 1.5, 1.4);
            p.line(&[(8.0, 7.0), (16.0, 7.0)], 1.1);
            p.line(&[(8.0, 11.0), (16.0, 11.0)], 1.1);
            p.line(&[(8.0, 15.0), (13.0, 15.0)], 1.1);
        }
        Icon::Image => {
            p.outline(3.0, 4.0, 18.0, 16.0, 1.5, 1.4);
            p.poly(&[
                (5.0, 18.0),
                (11.0, 11.0),
                (15.0, 16.0),
                (17.0, 14.0),
                (19.0, 18.0),
            ]);
            p.circle(8.0, 9.0, 1.6);
        }
        Icon::Shapes => {
            p.rrect(3.0, 3.0, 9.0, 9.0, 1.0);
            p.circle(16.0, 16.0, 5.0);
        }
        Icon::Button => {
            p.outline(2.5, 7.0, 19.0, 10.0, 5.0, 1.5);
            p.rrect(7.0, 11.0, 10.0, 2.0, 1.0);
        }
        Icon::Relationships => {
            p.rrect(3.0, 4.0, 7.0, 6.0, 1.0);
            p.rrect(14.0, 14.0, 7.0, 6.0, 1.0);
            p.line(&[(10.0, 7.0), (12.0, 7.0), (12.0, 17.0), (14.0, 17.0)], 1.4);
        }
        Icon::Sort => {
            p.line(&[(4.0, 6.0), (20.0, 6.0)], 1.5);
            p.line(&[(7.0, 12.0), (17.0, 12.0)], 1.5);
            p.line(&[(10.0, 18.0), (14.0, 18.0)], 1.5);
        }
        Icon::Interactions => {
            p.line(&[(4.0, 8.0), (18.0, 8.0)], 1.5);
            p.poly(&[(19.0, 8.0), (15.0, 5.0), (15.0, 11.0)]);
            p.line(&[(20.0, 16.0), (6.0, 16.0)], 1.5);
            p.poly(&[(5.0, 16.0), (9.0, 13.0), (9.0, 19.0)]);
        }
        Icon::Theme => {
            p.ring(12.0, 12.0, 8.5, 1.5);
            p.rrect_c(12.0, 12.0, 8.5, 8.5, 0.6, tint);
            p.rrect_c(12.0, 3.5, 8.5, 8.5, 0.6, gpui::rgb(0xF2C811));
        }
        Icon::Fit => {
            p.line(&[(3.0, 8.0), (3.0, 3.0), (8.0, 3.0)], 1.5);
            p.line(&[(16.0, 3.0), (21.0, 3.0), (21.0, 8.0)], 1.5);
            p.line(&[(21.0, 16.0), (21.0, 21.0), (16.0, 21.0)], 1.5);
            p.line(&[(8.0, 21.0), (3.0, 21.0), (3.0, 16.0)], 1.5);
        }
        Icon::Grid => {
            for i in 0..4 {
                let v = 3.0 + i as f32 * 6.0;
                p.line(&[(3.0, v), (21.0, v)], 1.0);
                p.line(&[(v, 3.0), (v, 21.0)], 1.0);
            }
        }
        Icon::Help => {
            p.ring(12.0, 12.0, 9.0, 1.5);
            p.glyph(9.2, 3.6, "?", 12.0);
        }
        Icon::Save => {
            p.rrect(3.0, 3.0, 18.0, 18.0, 2.0);
            p.rrect_c(7.0, 3.0, 10.0, 6.0, 0.6, gpui::rgb(0xF3F2F1));
            p.rrect_c(7.0, 13.0, 10.0, 8.0, 1.0, gpui::rgb(0xF3F2F1));
        }
        Icon::Open => {
            p.poly(&[
                (3.0, 6.0),
                (10.0, 6.0),
                (12.0, 9.0),
                (21.0, 9.0),
                (21.0, 20.0),
                (3.0, 20.0),
            ]);
        }
        Icon::Export => {
            p.line(&[(12.0, 3.0), (12.0, 14.0)], 1.6);
            p.poly(&[(12.0, 2.0), (8.0, 7.0), (16.0, 7.0)]);
            p.line(&[(4.0, 14.0), (4.0, 21.0), (20.0, 21.0), (20.0, 14.0)], 1.5);
        }
        Icon::Close => {
            p.line(&[(5.0, 5.0), (19.0, 19.0)], 1.6);
            p.line(&[(19.0, 5.0), (5.0, 19.0)], 1.6);
        }
        Icon::Plus => {
            p.line(&[(12.0, 4.0), (12.0, 20.0)], 1.6);
            p.line(&[(4.0, 12.0), (20.0, 12.0)], 1.6);
        }
        Icon::Minus => {
            p.line(&[(4.0, 12.0), (20.0, 12.0)], 1.6);
        }
        Icon::ChevronDown => p.line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)], 1.6),
        Icon::ChevronLeft => p.line(&[(15.0, 5.0), (9.0, 12.0), (15.0, 19.0)], 1.6),
        Icon::ChevronRight => p.line(&[(9.0, 5.0), (15.0, 12.0), (9.0, 19.0)], 1.6),
        Icon::Eye => {
            p.line(
                &[
                    (2.5, 12.0),
                    (7.0, 7.5),
                    (12.0, 6.5),
                    (17.0, 7.5),
                    (21.5, 12.0),
                ],
                1.4,
            );
            p.line(
                &[
                    (2.5, 12.0),
                    (7.0, 16.5),
                    (12.0, 17.5),
                    (17.0, 16.5),
                    (21.5, 12.0),
                ],
                1.4,
            );
            p.circle(12.0, 12.0, 2.4);
        }
        Icon::Report => {
            p.outline(3.0, 2.5, 18.0, 19.0, 1.5, 1.3);
            p.rrect(6.0, 12.0, 2.5, 6.0, 0.4);
            p.rrect(10.5, 8.0, 2.5, 10.0, 0.4);
            p.rrect(15.0, 10.0, 2.5, 8.0, 0.4);
        }
        Icon::DataView => {
            p.outline(2.5, 3.0, 19.0, 18.0, 1.5, 1.3);
            p.line(&[(2.5, 8.0), (21.5, 8.0)], 1.2);
            p.line(&[(9.0, 3.0), (9.0, 21.0)], 1.2);
            p.line(&[(15.5, 3.0), (15.5, 21.0)], 1.2);
        }
        Icon::ModelView => {
            p.rrect(2.5, 3.0, 7.0, 5.0, 1.0);
            p.rrect(14.5, 3.0, 7.0, 5.0, 1.0);
            p.rrect(8.5, 16.0, 7.0, 5.0, 1.0);
            p.line(&[(9.5, 8.0), (9.5, 12.0), (18.0, 12.0), (18.0, 8.0)], 1.2);
            p.line(&[(12.0, 12.0), (12.0, 16.0)], 1.2);
        }
        Icon::Filter => {
            p.poly(&[
                (3.0, 4.0),
                (21.0, 4.0),
                (14.5, 12.5),
                (14.5, 20.0),
                (9.5, 17.0),
                (9.5, 12.5),
            ]);
        }
        Icon::Search => {
            p.ring(10.5, 10.5, 6.5, 1.6);
            p.line(&[(15.5, 15.5), (21.0, 21.0)], 1.8);
        }
        Icon::ZoomIn => {
            p.ring(10.5, 10.5, 6.5, 1.6);
            p.line(&[(15.5, 15.5), (21.0, 21.0)], 1.8);
            p.line(&[(7.5, 10.5), (13.5, 10.5)], 1.4);
            p.line(&[(10.5, 7.5), (10.5, 13.5)], 1.4);
        }
        Icon::ZoomOut => {
            p.ring(10.5, 10.5, 6.5, 1.6);
            p.line(&[(15.5, 15.5), (21.0, 21.0)], 1.8);
            p.line(&[(7.5, 10.5), (13.5, 10.5)], 1.4);
        }
        Icon::Dot => p.circle(12.0, 12.0, 2.2),
        Icon::Chart(kind) => chart(p, kind, tint),
    }
}

fn chart(p: &mut Pen, kind: VisualKind, tint: Rgba) {
    let blue = gpui::rgb(BLUE);
    let yellow = gpui::rgb(YELLOW);
    match kind {
        VisualKind::Column => {
            p.rrect_c(3.0, 12.0, 4.0, 9.0, 0.6, blue);
            p.rrect_c(9.0, 7.0, 4.0, 14.0, 0.6, blue);
            p.rrect_c(15.0, 10.0, 4.0, 11.0, 0.6, yellow);
            p.line(&[(2.5, 21.5), (21.5, 21.5)], 1.0);
        }
        VisualKind::Bar => {
            p.rrect_c(3.0, 4.0, 14.0, 4.0, 0.6, blue);
            p.rrect_c(3.0, 10.0, 18.0, 4.0, 0.6, yellow);
            p.rrect_c(3.0, 16.0, 10.0, 4.0, 0.6, blue);
        }
        VisualKind::Line => {
            p.line(
                &[
                    (3.0, 16.0),
                    (8.0, 10.0),
                    (12.0, 13.0),
                    (18.0, 5.0),
                    (21.0, 7.0),
                ],
                1.8,
            );
            p.circle_c(8.0, 10.0, 1.5, yellow);
            p.circle_c(18.0, 5.0, 1.5, yellow);
            p.line(&[(2.5, 21.5), (21.5, 21.5)], 1.0);
        }
        VisualKind::Area => {
            p.poly(&[
                (3.0, 19.0),
                (3.0, 15.0),
                (9.0, 8.0),
                (14.0, 12.0),
                (21.0, 5.0),
                (21.0, 19.0),
            ]);
            p.line(&[(3.0, 15.0), (9.0, 8.0), (14.0, 12.0), (21.0, 5.0)], 1.4);
        }
        VisualKind::Scatter => {
            p.circle_c(7.0, 15.0, 2.0, blue);
            p.circle_c(13.0, 8.0, 2.0, yellow);
            p.circle_c(17.0, 16.0, 2.0, blue);
            p.circle_c(9.0, 6.0, 1.6, yellow);
            p.line(&[(2.5, 21.5), (21.5, 21.5)], 1.0);
            p.line(&[(2.5, 2.5), (2.5, 21.5)], 1.0);
        }
        VisualKind::Pie => {
            p.circle_c(11.0, 12.0, 8.0, blue);
            p.poly(&[(11.0, 12.0), (11.0, 4.0), (19.0, 10.0), (15.0, 18.0)]);
        }
        VisualKind::Donut => {
            p.ring(11.0, 12.0, 8.0, 5.0);
            p.rrect_c(18.0, 3.0, 3.0, 3.0, 1.5, yellow);
        }
        VisualKind::Table => {
            p.outline(2.5, 3.5, 19.0, 17.0, 1.0, 1.3);
            p.line(&[(2.5, 9.0), (21.5, 9.0)], 1.1);
            p.line(&[(2.5, 14.5), (21.5, 14.5)], 1.1);
            p.line(&[(9.0, 3.5), (9.0, 20.5)], 1.1);
            p.line(&[(15.5, 3.5), (15.5, 20.5)], 1.1);
        }
        VisualKind::Kpi => {
            p.glyph(1.5, 3.0, "120", 13.0);
            p.rrect_c(4.0, 17.0, 16.0, 2.0, 1.0, yellow);
        }
        VisualKind::Card => {
            p.rrect_c(3.0, 5.0, 18.0, 14.0, 2.0, blue);
            p.glyph(5.0, 6.0, "42", 11.0);
        }
        VisualKind::Text => {
            p.glyph(3.0, 1.5, "T", 18.0);
            p.line(&[(4.0, 19.0), (20.0, 19.0)], 1.2);
        }
        VisualKind::Slicer => {
            p.outline(3.0, 4.0, 5.0, 5.0, 1.0, 1.2);
            p.rrect_c(3.0, 11.0, 5.0, 5.0, 1.0, blue);
            p.outline(3.0, 18.0, 4.0, 4.0, 1.0, 1.2);
            p.line(&[(10.5, 6.5), (21.0, 6.5)], 1.4);
            p.line(&[(10.5, 13.5), (19.0, 13.5)], 1.4);
            p.line(&[(10.5, 20.0), (17.0, 20.0)], 1.4);
        }
        VisualKind::Matrix => {
            p.outline(2.5, 3.5, 19.0, 17.0, 1.0, 1.3);
            p.rrect_c(2.5, 3.5, 19.0, 5.0, 0.6, blue);
            p.rrect_c(2.5, 3.5, 6.0, 17.0, 0.6, blue);
            p.line(&[(8.5, 14.0), (21.5, 14.0)], 1.0);
            p.line(&[(15.0, 8.5), (15.0, 20.5)], 1.0);
        }
        VisualKind::Waterfall => {
            p.rrect_c(3.0, 8.0, 4.0, 13.0, 0.6, blue);
            p.rrect_c(8.0, 5.0, 4.0, 4.0, 0.6, gpui::rgb(0x1AAB40));
            p.rrect_c(13.0, 5.0, 4.0, 6.0, 0.6, gpui::rgb(0xD64554));
            p.rrect_c(18.0, 11.0, 4.0, 10.0, 0.6, yellow);
            p.line(&[(2.5, 21.5), (21.5, 21.5)], 1.0);
        }
        VisualKind::Funnel => {
            p.rrect_c(2.0, 4.0, 20.0, 4.0, 0.6, blue);
            p.rrect_c(5.0, 10.0, 14.0, 4.0, 0.6, blue);
            p.rrect_c(8.0, 16.0, 8.0, 4.0, 0.6, yellow);
        }
        VisualKind::Gauge => {
            p.ring(12.0, 16.0, 9.0, 3.0);
            p.line(&[(12.0, 16.0), (17.0, 9.0)], 1.8);
            p.circle_c(12.0, 16.0, 1.8, yellow);
        }
        VisualKind::Treemap => {
            p.rrect_c(2.5, 3.5, 11.0, 17.0, 0.6, blue);
            p.rrect_c(14.5, 3.5, 7.0, 9.0, 0.6, yellow);
            p.rrect_c(14.5, 13.5, 7.0, 7.0, 0.6, blue);
        }
        VisualKind::Combo => {
            p.rrect_c(3.0, 12.0, 4.0, 9.0, 0.6, blue);
            p.rrect_c(10.0, 9.0, 4.0, 12.0, 0.6, blue);
            p.rrect_c(17.0, 14.0, 4.0, 7.0, 0.6, blue);
            p.line(&[(4.0, 9.0), (11.0, 5.0), (19.0, 8.0)], 1.6);
            p.circle_c(11.0, 5.0, 1.5, yellow);
        }
        VisualKind::MultiRowCard => {
            p.rrect_c(3.0, 4.0, 2.0, 6.0, 1.0, blue);
            p.line(&[(7.0, 5.5), (20.0, 5.5)], 1.6);
            p.line(&[(7.0, 9.0), (15.0, 9.0)], 1.0);
            p.rrect_c(3.0, 14.0, 2.0, 6.0, 1.0, yellow);
            p.line(&[(7.0, 15.5), (20.0, 15.5)], 1.6);
            p.line(&[(7.0, 19.0), (15.0, 19.0)], 1.0);
        }
    }
    let _ = tint;
}
