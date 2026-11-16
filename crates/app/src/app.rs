//! The GraphCraft window: fields, canvas, inspector and the agent console.

use crate::paint::{self, View};
use crate::ui::*;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, SharedString, Window, WindowBounds,
    WindowOptions, div, point, prelude::*, px, rgb, size,
};
use graphcraft_core::dashboard::Selection;
use graphcraft_core::dataset::FieldRef;
use graphcraft_core::scene::{Rect, Scene};
use graphcraft_core::theme::palette;
use graphcraft_core::tools;
use graphcraft_core::value::now_millis;
use graphcraft_core::visual::{Bound, LegendPosition, Role, VisualKind};
use graphcraft_core::workspace::Workspace;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TOP_H: f32 = 56.0;
const LEFT_W: f32 = 246.0;
const RIGHT_W: f32 = 316.0;
const AGENT_H: f32 = 206.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum DragMode {
    Move,
    Resize,
}

#[derive(Clone, Debug)]
struct Drag {
    id: String,
    mode: DragMode,
    start: (f32, f32),
    orig: Rect,
    changed: bool,
}

#[derive(Clone, Debug)]
struct Hover {
    text: String,
    at: Point<Pixels>,
}

#[derive(Clone, Debug)]
struct FeedLine {
    who: String,
    text: String,
}

pub struct AppState {
    ws: Arc<Mutex<Workspace>>,
    selected: Option<String>,
    hover: Option<Hover>,
    drag: Option<Drag>,
    scene: Option<Scene>,
    scene_rev: u64,
    scene_sel: String,
    scene_size: (f32, f32),
    seen_rev: u64,
    seen_actions: usize,
    feed: Vec<FeedLine>,
    agent_input: String,
    agent_focus: FocusHandle,
    search: String,
    search_focus: FocusHandle,
    mcp_tcp: String,
    mcp_http: String,
    show_connect: bool,
}

impl AppState {
    pub fn new(
        ws: Arc<Mutex<Workspace>>,
        mcp_tcp: String,
        mcp_http: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = Self {
            ws,
            selected: None,
            hover: None,
            drag: None,
            scene: None,
            scene_rev: 0,
            scene_sel: String::new(),
            scene_size: (0.0, 0.0),
            seen_rev: 0,
            seen_actions: 0,
            feed: vec![FeedLine {
                who: "system".into(),
                text: "Workspace ready. Try \"revenue by month as a line chart\", or connect an MCP agent on the right."
                    .into(),
            }],
            agent_input: String::new(),
            agent_focus: cx.focus_handle(),
            search: String::new(),
            search_focus: cx.focus_handle(),
            mcp_tcp,
            mcp_http,
            show_connect: false,
        };
        let _ = window;
        // Poll the shared workspace so edits made by an MCP agent appear live.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                let ok = this
                    .update(cx, |this, cx| {
                        if this.pick_up_external_changes() {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();
        state
    }

    fn pick_up_external_changes(&mut self) -> bool {
        let (rev, actions) = {
            let ws = self.ws.lock().unwrap();
            (ws.revision, ws.actions.len())
        };
        if rev != self.seen_rev || actions != self.seen_actions {
            self.seen_rev = rev;
            self.seen_actions = actions;
            self.scene = None;
            true
        } else {
            false
        }
    }

    fn invalidate(&mut self) {
        self.scene = None;
        if let Ok(ws) = self.ws.lock() {
            self.seen_rev = ws.revision;
            self.seen_actions = ws.actions.len();
        }
    }

    fn push_feed(&mut self, who: &str, text: &str) {
        self.feed.push(FeedLine {
            who: who.into(),
            text: text.lines().take(4).collect::<Vec<_>>().join("\n"),
        });
        if self.feed.len() > 40 {
            self.feed.remove(0);
        }
    }

    fn run(
        &mut self,
        tool: &str,
        args: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let res = {
            let mut ws = self.ws.lock().unwrap();
            tools::call(&mut ws, tool, &args, "human")
        };
        match res {
            Ok(o) => {
                self.push_feed("you", &o.text);
                self.invalidate();
                cx.notify();
                Ok(o.text)
            }
            Err(e) => {
                self.push_feed("error", &e);
                cx.notify();
                Err(e)
            }
        }
    }

    fn ensure_scene(&mut self, width: f32, height: f32) -> Scene {
        let sel = {
            let ws = self.ws.lock().unwrap();
            ws.dashboard
                .selection
                .as_ref()
                .map(|s| format!("{}|{}", s.source_visual, s.values.join(",")))
                .unwrap_or_default()
        };
        let rev = self.ws.lock().unwrap().revision;
        let stale = self.scene.is_none()
            || rev != self.scene_rev
            || sel != self.scene_sel
            || (width - self.scene_size.0).abs() > 0.5
            || (height - self.scene_size.1).abs() > 0.5;
        if stale {
            let ws = self.ws.lock().unwrap();
            self.scene = Some(ws.scene(width, height));
            self.scene_rev = rev;
            self.scene_sel = sel;
            self.scene_size = (width, height);
        }
        self.scene
            .clone()
            .unwrap_or_else(|| Scene::new(width, height, "#fff"))
    }

    // ---------------------------------------------------------------------
    // Mutations
    // ---------------------------------------------------------------------

    fn add_field(&mut self, spec: String, measure: bool, cx: &mut Context<Self>) {
        let selected = self.selected.clone();
        if let Some(id) = selected {
            let role = if measure {
                Role::Values
            } else {
                Role::Category
            };
            let existing: Vec<String> = {
                let ws = self.ws.lock().unwrap();
                ws.dashboard
                    .get(&id)
                    .map(|v| {
                        v.bindings_of(role)
                            .map(|b| b.bound.query_ref())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            let mut fields = existing;
            if !fields.iter().any(|f| f == &spec) {
                fields.push(spec.clone());
            }
            let _ = self.run(
                "graphcraft_set_encoding",
                json!({"visual_id": id, "role": role.label().to_lowercase(), "fields": fields}),
                cx,
            );
        } else {
            let kind = if measure { "card" } else { "table" };
            let role = if measure { "values" } else { "category" };
            let _ = self.run(
                "graphcraft_create_visual",
                json!({
                    "kind": kind,
                    "title": spec.split('.').last().unwrap_or(&spec),
                    "fields": { role: [spec] }
                }),
                cx,
            );
        }
    }

    fn apply_visual_objects(
        &mut self,
        id: &str,
        objects: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let _ = self.run(
            "graphcraft_set_format",
            json!({ "visual_id": id, "objects": objects }),
            cx,
        );
    }

    fn submit_agent(&mut self, cx: &mut Context<Self>) {
        let text = self.agent_input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.agent_input.clear();
        self.push_feed("you", &text);
        let selected = self.selected.clone();
        let mut args = json!({ "instruction": text });
        if let Some(id) = selected {
            args["visual_id"] = json!(id);
        }
        let res = {
            let mut ws = self.ws.lock().unwrap();
            tools::call(&mut ws, "graphcraft_plan", &args, "agent")
        };
        match res {
            Ok(o) => self.push_feed("agent", &o.text),
            Err(e) => self.push_feed("error", &e),
        }
        self.invalidate();
        cx.notify();
    }

    fn open_csv(&mut self, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv", "tsv", "txt"])
            .set_title("Load a CSV into GraphCraft")
            .pick_file()
        else {
            return;
        };
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("CSV")
            .to_string();
        if self
            .run(
                "graphcraft_load_csv",
                json!({ "path": path.to_string_lossy(), "name": name }),
                cx,
            )
            .is_ok()
        {
            // Offer a first visual from the inferred columns.
            let (cat, num) = {
                let ws = self.ws.lock().unwrap();
                let ds = ws.ds();
                let table = ds.tables.first();
                let cat = table.and_then(|t| {
                    t.columns
                        .iter()
                        .find(|c| matches!(c.data_type, graphcraft_core::value::DataType::Text))
                        .map(|c| FieldRef::new(&t.name, &c.name))
                });
                let num = table.and_then(|t| {
                    t.columns
                        .iter()
                        .find(|c| c.data_type.is_numeric())
                        .map(|c| FieldRef::new(&t.name, &c.name))
                });
                (cat, num)
            };
            if let (Some(cat), Some(num)) = (cat, num) {
                let _ = self.run(
                    "graphcraft_create_visual",
                    json!({
                        "kind": "bar",
                        "title": format!("{} by {}", num.column, cat.column),
                        "fields": {
                            "category": [cat.query_ref()],
                            "values": [format!("Sum({})", num.query_ref())]
                        }
                    }),
                    cx,
                );
            }
        }
    }

    fn save_project(&mut self, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("GraphCraft project", &["json"])
            .set_file_name("graphcraft.json")
            .save_file()
        else {
            return;
        };
        let _ = self.run(
            "graphcraft_save",
            json!({ "path": path.to_string_lossy() }),
            cx,
        );
    }

    fn export_png(&mut self, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("graphcraft-dashboard.png")
            .save_file()
        else {
            return;
        };
        let _ = self.run(
            "graphcraft_export",
            json!({ "path": path.to_string_lossy(), "format": "png", "scale": 2.0 }),
            cx,
        );
    }

    // ---------------------------------------------------------------------
    // Canvas interaction
    // ---------------------------------------------------------------------

    fn canvas_point(view: View, p: Point<Pixels>) -> Point<f32> {
        Point::<f32>::new(
            (f32::from(p.x) - f32::from(view.origin.x)) / view.scale,
            (f32::from(p.y) - f32::from(view.origin.y)) / view.scale,
        )
    }

    fn on_canvas_down(&mut self, ev: &MouseDownEvent, view: View, cx: &mut Context<Self>) {
        let p = Self::canvas_point(view, ev.position);
        let (visual, hit) = {
            let ws = self.ws.lock().unwrap();
            let visual = ws.dashboard.visual_at(p.x, p.y).cloned();
            let hit = self.scene.as_ref().and_then(|s| {
                s.hit_at(graphcraft_core::scene::Point::new(p.x, p.y))
                    .cloned()
            });
            (visual, hit)
        };
        if let Some(v) = visual {
            self.selected = Some(v.id.clone());
            let near_corner = (p.x - (v.x + v.w)).abs() < 14.0 && (p.y - (v.y + v.h)).abs() < 14.0;
            let on_title = p.y - v.y < 30.0;
            if near_corner {
                self.drag = Some(Drag {
                    id: v.id.clone(),
                    mode: DragMode::Resize,
                    start: (p.x, p.y),
                    orig: Rect::new(v.x, v.y, v.w, v.h),
                    changed: false,
                });
            } else if on_title {
                self.drag = Some(Drag {
                    id: v.id.clone(),
                    mode: DragMode::Move,
                    start: (p.x, p.y),
                    orig: Rect::new(v.x, v.y, v.w, v.h),
                    changed: false,
                });
            } else if let Some(h) = hit {
                if let Some(cat) = h.category {
                    let sel = Selection {
                        source_visual: v.id.clone(),
                        table: h
                            .extra
                            .iter()
                            .find(|(k, _)| k == "table")
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| {
                                v.bindings_of(Role::Category)
                                    .find_map(|b| match &b.bound {
                                        Bound::Field { field } => Some(field.table.clone()),
                                        _ => None,
                                    })
                                    .unwrap_or_default()
                            }),
                        column: v
                            .bindings_of(Role::Category)
                            .find_map(|b| match &b.bound {
                                Bound::Field { field } => Some(field.column.clone()),
                                _ => None,
                            })
                            .unwrap_or_default(),
                        values: vec![cat],
                    };
                    self.ws.lock().unwrap().set_selection(Some(sel));
                    self.scene = None;
                }
            }
        } else {
            self.selected = None;
            self.ws.lock().unwrap().set_selection(None);
            self.scene = None;
        }
        cx.notify();
    }

    fn on_canvas_move(&mut self, ev: &MouseMoveEvent, view: View, cx: &mut Context<Self>) {
        let p = Self::canvas_point(view, ev.position);
        if let Some(drag) = self.drag.clone() {
            let dx = p.x - drag.start.0;
            let dy = p.y - drag.start.1;
            let mut ws = self.ws.lock().unwrap();
            if let Some(v) = ws.dashboard.get_mut(&drag.id) {
                match drag.mode {
                    DragMode::Move => {
                        v.x = (drag.orig.x + dx).max(0.0);
                        v.y = (drag.orig.y + dy).max(0.0);
                    }
                    DragMode::Resize => {
                        v.w = (drag.orig.w + dx).max(140.0);
                        v.h = (drag.orig.h + dy).max(100.0);
                    }
                }
            }
            drop(ws);
            if let Some(d) = &mut self.drag {
                d.changed = true;
            }
            self.scene = None;
            cx.notify();
            return;
        }
        let next = {
            let ws = self.ws.lock().unwrap();
            let hover_visual = ws.dashboard.visual_at(p.x, p.y).map(|v| v.id.clone());
            self.scene.as_ref().and_then(|s| {
                s.hit_at(graphcraft_core::scene::Point::new(p.x, p.y))
                    .map(|h| {
                        let title = ws
                            .dashboard
                            .get(&h.visual_id)
                            .map(|v| v.title.clone())
                            .unwrap_or_default();
                        let mut lines = vec![title];
                        if let Some(c) = &h.category {
                            lines.push(format!(
                                "{}: {}",
                                if h.series.is_some() {
                                    "category"
                                } else {
                                    "value"
                                },
                                c
                            ));
                        }
                        if let Some(s) = &h.series {
                            if h.category.is_some() {
                                lines.push(format!("series: {s}"));
                            }
                        }
                        if let Some(v) = h.value {
                            lines.push(format!("{}", graphcraft_core::value::format_compact(v)));
                        }
                        for (k, v) in &h.extra {
                            lines.push(format!("{k}: {v}"));
                        }
                        let _ = hover_visual;
                        Hover {
                            text: lines.join("\n"),
                            at: ev.position,
                        }
                    })
            })
        };
        let changed = match (&self.hover, &next) {
            (None, None) => false,
            (Some(a), Some(b)) => a.text != b.text || a.at != b.at,
            _ => true,
        };
        if changed {
            self.hover = next;
            cx.notify();
        }
    }

    fn on_canvas_up(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.take() {
            if drag.changed {
                // Reset, then apply once so undo restores the original rect.
                let mut ws = self.ws.lock().unwrap();
                if let Some(v) = ws.dashboard.get_mut(&drag.id) {
                    let final_rect = Rect::new(v.x, v.y, v.w, v.h);
                    v.x = drag.orig.x;
                    v.y = drag.orig.y;
                    v.w = drag.orig.w;
                    v.h = drag.orig.h;
                    let id = drag.id.clone();
                    let summary = match drag.mode {
                        DragMode::Move => format!("Moved {id}"),
                        DragMode::Resize => format!("Resized {id}"),
                    };
                    let tool = match drag.mode {
                        DragMode::Move => "graphcraft_move_visual",
                        DragMode::Resize => "graphcraft_resize_visual",
                    };
                    let _ = ws.apply("human", tool, summary, None, |w| {
                        if let Some(v) = w.dashboard.get_mut(&id) {
                            v.x = final_rect.x;
                            v.y = final_rect.y;
                            v.w = final_rect.w;
                            v.h = final_rect.h;
                        }
                        Ok(())
                    });
                }
                drop(ws);
                self.invalidate();
            }
            cx.notify();
        }
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    fn top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let (name, dataset, rev, theme_name) = {
            let ws = self.ws.lock().unwrap();
            (
                ws.name.clone(),
                ws.ds().name.clone(),
                ws.revision,
                ws.dashboard.theme.clone(),
            )
        };
        let mut swatches: Vec<AnyElement> = Vec::new();
        for p in graphcraft_core::theme::palette_names() {
            let first = palette(p).first().cloned().unwrap_or_else(|| "#888".into());
            let active = p == &theme_name;
            let pname = p.to_string();
            swatches.push(
                div()
                    .id(SharedString::from(format!("pal-{p}")))
                    .size(px(18.))
                    .rounded(px(9.))
                    .bg(rgb_str(&first))
                    .border_2()
                    .border_color(rgb(if active { ACCENT } else { PANEL }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.run("graphcraft_set_theme", json!({ "theme": pname }), cx);
                    }))
                    .into_any_element(),
            );
        }
        div()
            .h(px(TOP_H))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(28.))
                            .rounded(px(8.))
                            .bg(rgb(ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(0x1B1710))
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(15.))
                            .child("G"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                label("GraphCraft", TEXT, 14.0).font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(label(
                                format!("{name} · {dataset} · rev {rev}"),
                                FAINT,
                                10.5,
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(icon_dot(MINT))
                            .child(label(format!("MCP {}", self.mcp_tcp), MUTED, 10.5)),
                    )
                    .child(div().flex().items_center().gap_1().children(swatches))
                    .child(btn("CSV", false).on_click(cx.listener(|this, _, _, cx| {
                        this.push_feed("you", "Opening a CSV…");
                        this.open_csv(cx);
                    })))
                    .child(
                        btn("Save", false)
                            .on_click(cx.listener(|this, _, _, cx| this.save_project(cx))),
                    )
                    .child(
                        btn("PNG", true)
                            .on_click(cx.listener(|this, _, _, cx| this.export_png(cx))),
                    ),
            )
            .into_any_element()
    }

    fn left_panel(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        #[derive(Clone)]
        struct Row {
            table: String,
            name: String,
            dtype: String,
            measure: bool,
        }
        let (tables, rows): (Vec<(String, usize)>, Vec<Row>) = {
            let ws = self.ws.lock().unwrap();
            let ds = ws.ds();
            let q = self.search.to_lowercase();
            let mut rows = Vec::new();
            for t in &ds.tables {
                for c in &t.columns {
                    if c.hidden {
                        continue;
                    }
                    let name = c.name.clone();
                    if !q.is_empty()
                        && !name.to_lowercase().contains(&q)
                        && !t.name.to_lowercase().contains(&q)
                    {
                        continue;
                    }
                    rows.push(Row {
                        table: t.name.clone(),
                        name,
                        dtype: c.data_type.label().to_string(),
                        measure: false,
                    });
                }
            }
            for m in &ds.measures {
                let name = m.display().to_string();
                if !q.is_empty() && !name.to_lowercase().contains(&q) {
                    continue;
                }
                rows.push(Row {
                    table: m.table().to_string(),
                    name,
                    dtype: "measure".into(),
                    measure: true,
                });
            }
            let tables = ds
                .tables
                .iter()
                .map(|t| (t.name.clone(), t.rows.len()))
                .collect();
            (tables, rows)
        };

        let mut list: Vec<AnyElement> = Vec::new();
        let mut last_table = String::new();
        for row in rows {
            if row.table != last_table {
                last_table = row.table.clone();
                let count = tables
                    .iter()
                    .find(|(n, _)| n == &last_table)
                    .map(|(_, c)| *c)
                    .unwrap_or(0);
                list.push(
                    div()
                        .mt_2()
                        .mb_1()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            label(last_table.clone(), 0xB7C6BD, 10.5)
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(label(format!("{count} rows"), FAINT, 9.5))
                        .into_any_element(),
                );
            }
            let is_measure = row.measure;
            let spec = if is_measure {
                format!("{}.{}", row.table, row.name)
            } else {
                format!("{}.{}", row.table, row.name)
            };
            let label_text = if is_measure {
                format!("Æ’x  {}", row.name)
            } else {
                format!("    {}", row.name)
            };
            let dtype = row.dtype.clone();
            list.push(
                div()
                    .id(SharedString::from(format!("fld-{spec}")))
                    .h(px(24.))
                    .px_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL_2)))
                    .on_click(cx.listener({
                        let spec = spec.clone();
                        let m = is_measure;
                        move |this, _, _, cx| this.add_field(spec.clone(), m, cx)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(label(
                                label_text,
                                if is_measure { 0xA9C0B4 } else { TEXT },
                                11.5,
                            ))
                            .child(label(dtype, FAINT, 9.0)),
                    )
                    .into_any_element(),
            );
        }
        if list.is_empty() {
            list.push(
                label("No fields match.", FAINT, 11.0)
                    .p_2()
                    .into_any_element(),
            );
        }

        let mut search_el: Vec<AnyElement> = Vec::new();
        search_el.push(
            div()
                .track_focus(&self.search_focus)
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    let k = &ev.keystroke;
                    if k.key == "backspace" {
                        this.search.pop();
                    } else if k.key == "escape" {
                        this.search.clear();
                    } else if let Some(ch) = &k.key_char {
                        if !k.modifiers.control && !k.modifiers.platform {
                            this.search.push_str(ch);
                        }
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.search_focus.focus(window);
                        cx.notify();
                    }),
                )
                .child(text_field(
                    &self.search,
                    "Search fields",
                    self.search_focus.is_focused(window),
                    None,
                ))
                .into_any_element(),
        );

        div()
            .w(px(LEFT_W))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(label("Fields", TEXT, 12.0).font_weight(FontWeight::SEMIBOLD))
                            .child(chip("model", true)),
                    )
                    .child(search_el.remove(0)),
            )
            .child(rule())
            .child(
                div()
                    .id("field-list")
                    .flex_1()
                    .overflow_scroll()
                    .px_2()
                    .pb_3()
                    .children(list),
            )
            .child(rule())
            .child(
                div()
                    .p_2()
                    .child(label(
                        "Click a field to add it to the selected visual. Nothing selected → it creates one.",
                        FAINT,
                        9.5,
                    )),
            )
            .into_any_element()
    }

    fn canvas_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // The Windows backend can report the physical size as the logical
        // viewport; divide by the display scale so the layout matches the
        // surface the renderer paints into.
        let viewport = window.viewport_size();
        let sf = window.scale_factor();
        let vw = f32::from(viewport.width) / sf;
        let vh = f32::from(viewport.height) / sf;
        let center_w = (vw - LEFT_W - RIGHT_W).max(320.0);
        let center_h = (vh - TOP_H - AGENT_H).max(220.0);
        let (cw, ch, canvas_w, canvas_h) = {
            let ws = self.ws.lock().unwrap();
            (
                ws.dashboard.canvas_width,
                ws.dashboard.canvas_height,
                ws.dashboard.canvas_width,
                ws.dashboard.canvas_height,
            )
        };
        let pad = 24.0;
        let scale = ((center_w - pad * 2.0) / cw)
            .min((center_h - pad * 2.0) / ch)
            .clamp(0.32, 1.6);
        let origin = point(
            px(LEFT_W + (center_w - canvas_w * scale) / 2.0),
            px(TOP_H + (center_h - canvas_h * scale) / 2.0),
        );
        let view = View::new(origin, scale);
        let scene = self.ensure_scene(canvas_w, canvas_h);
        let (sel_rect, selection_label) = {
            let ws = self.ws.lock().unwrap();
            let sel_rect = self
                .selected
                .as_ref()
                .and_then(|id| ws.dashboard.get(id))
                .map(|v| Rect::new(v.x, v.y, v.w, v.h));
            let selection_label = ws
                .dashboard
                .selection
                .as_ref()
                .map(|s| format!("{} = {}", s.column, s.values.join(", ")));
            (sel_rect, selection_label)
        };
        let accent = rgb(ACCENT);
        let scene_for_paint = scene.clone();
        let view_for_paint = view;
        let scene_for_move = scene;
        let selected_id = self.selected.clone();

        let mut overlay: Vec<AnyElement> = Vec::new();
        if let Some(r) = sel_rect {
            overlay.push(
                div()
                    .absolute()
                    .left(view.p(r.x, r.y).x - px(LEFT_W))
                    .top(view.p(r.x, r.y).y - px(TOP_H))
                    .w(px(r.w * scale))
                    .h(px(r.h * scale))
                    .border_2()
                    .border_color(accent)
                    .rounded(px(10.))
                    .into_any_element(),
            );
            overlay.push(
                div()
                    .absolute()
                    .left(view.p(r.x + r.w, r.y + r.h).x - px(LEFT_W) - px(7.))
                    .top(view.p(r.x + r.w, r.y + r.h).y - px(TOP_H) - px(7.))
                    .size(px(10.))
                    .rounded(px(3.))
                    .bg(accent)
                    .into_any_element(),
            );
        }
        if let Some(text) = &selection_label {
            overlay.push(
                div()
                    .absolute()
                    .left(px(16.))
                    .top(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .h(px(24.))
                            .rounded(px(12.))
                            .bg(rgb(0x223029))
                            .border_1()
                            .border_color(rgb(0x3A5546))
                            .child(label(format!("cross-filter · {text}"), MINT, 10.5))
                            .child(ghost_btn("clear").on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.run("graphcraft_clear_selection", json!({}), cx);
                            }))),
                    )
                    .into_any_element(),
            );
        }

        let _ = &selected_id;
        let _ = &scene_for_move;
        div()
            .flex_1()
            .h_full()
            .relative()
            .bg(rgb(CANVAS))
            .child(
                gpui::canvas(
                    move |_, _, _| {},
                    move |_, _, window, cx| {
                        paint::paint_scene(&scene_for_paint, view_for_paint, window, cx);
                    },
                )
                .absolute()
                .left_0()
                .top_0()
                .w_full()
                .h_full(),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.on_canvas_down(ev, view, cx)
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                        this.on_canvas_move(ev, view, cx)
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseUpEvent, _, cx| this.on_canvas_up(ev, cx)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h_full()
                    .children(overlay),
            )
            .into_any_element()
    }

    fn right_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected.clone();
        let (visual, findings, theme_name, dash_visuals, palette_now) = {
            let ws = self.ws.lock().unwrap();
            let visual = selected
                .as_ref()
                .and_then(|id| ws.dashboard.get(id))
                .cloned();
            let mut findings = ws.audit();
            if let Some(id) = &selected {
                findings.retain(|f| {
                    f.visual_id.as_deref() == Some(id.as_str()) || f.visual_id.is_none()
                });
            }
            (
                visual,
                findings.into_iter().take(4).collect::<Vec<_>>(),
                ws.dashboard.theme.clone(),
                ws.dashboard.visuals.len(),
                ws.dashboard.selection.as_ref().map(|s| s.values.join(", ")),
            )
        };

        let mut body: Vec<AnyElement> = Vec::new();
        body.push(
            div()
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .child(label("Inspector", TEXT, 12.0).font_weight(FontWeight::SEMIBOLD))
                .child(chip(
                    if selected.is_some() {
                        "visual"
                    } else {
                        "dashboard"
                    },
                    false,
                ))
                .into_any_element(),
        );
        body.push(rule().into_any_element());

        match visual {
            None => {
                body.push(
                    div()
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .p_3()
                                .rounded(px(8.))
                                .bg(rgb(PANEL_2))
                                .border_1()
                                .border_color(rgb(BORDER))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(label("Nothing selected", TEXT, 12.0))
                                .child(label(
                                    "Click a visual to inspect its field wells and format. Click a mark to cross-filter every other visual.",
                                    MUTED,
                                    10.5,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(label(format!("{dash_visuals} visuals"), TEXT, 11.5))
                                .child(label(format!("palette · {theme_name}"), MUTED, 10.5))
                                .child(label(
                                    if palette_now.is_some() {
                                        format!("cross-filter · {}", palette_now.clone().unwrap_or_default())
                                    } else {
                                        "no cross-filter".into()
                                    },
                                    MUTED,
                                    10.5,
                                )),
                        )
                        .child(rule())
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(small_btn("Auto layout").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let _ = this.run("graphcraft_auto_layout", json!({}), cx);
                                    },
                                )))
                                .child(small_btn("Undo").on_click(cx.listener(|this, _, _, cx| {
                                    let _ = this.run("graphcraft_undo", json!({}), cx);
                                })))
                                .child(small_btn("Redo").on_click(cx.listener(|this, _, _, cx| {
                                    let _ = this.run("graphcraft_redo", json!({}), cx);
                                }))),
                        )
                        .into_any_element(),
                );
                body.push(self.audit_block(&findings).into_any_element());
            }
            Some(v) => {
                // Kind picker
                let mut kinds: Vec<AnyElement> = Vec::new();
                for k in [
                    VisualKind::Column,
                    VisualKind::Bar,
                    VisualKind::Line,
                    VisualKind::Area,
                    VisualKind::Pie,
                ] {
                    let active = v.kind == k;
                    let label = match k {
                        VisualKind::Column => "Col",
                        VisualKind::Bar => "Bar",
                        VisualKind::Line => "Line",
                        VisualKind::Area => "Area",
                        VisualKind::Pie => "Pie",
                        _ => "?",
                    };
                    let id = v.id.clone();
                    let slug = k.slug().to_string();
                    kinds.push(
                        div()
                            .id(SharedString::from(format!("kind-{slug}")))
                            .h(px(26.))
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .text_size(px(10.5))
                            .bg(rgb(if active { 0x2C3A32 } else { PANEL_3 }))
                            .text_color(rgb(if active { MINT } else { MUTED }))
                            .hover(|d| d.bg(rgb(0x2B3833)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.run(
                                    "graphcraft_set_visual_kind",
                                    json!({ "visual_id": id, "kind": slug }),
                                    cx,
                                );
                            }))
                            .child(label)
                            .into_any_element(),
                    );
                }
                let vid = v.id.clone();
                body.push(
                    div()
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    label(v.title.clone(), TEXT, 12.5)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(label(
                                    format!(
                                        "{} · {} · {:.0}×{:.0}",
                                        v.id,
                                        v.kind.label(),
                                        v.w,
                                        v.h
                                    ),
                                    FAINT,
                                    10.0,
                                )),
                        )
                        .child(div().flex().flex_wrap().gap_1().children(kinds))
                        .into_any_element(),
                );

                // Wells
                let mut wells: Vec<AnyElement> = Vec::new();
                for role in [Role::Category, Role::Series, Role::Values, Role::Size] {
                    let items: Vec<&graphcraft_core::visual::Binding> =
                        v.bindings_of(role).collect();
                    if items.is_empty() && role != Role::Category {
                        continue;
                    }
                    let mut chips_row: Vec<AnyElement> = Vec::new();
                    for b in &items {
                        let spec = b.bound.query_ref();
                        let keep: Vec<String> = items
                            .iter()
                            .filter(|x| x.bound.query_ref() != spec)
                            .map(|x| x.bound.query_ref())
                            .collect();
                        let id = vid.clone();
                        let role_name = role.label().to_lowercase();
                        let spec2 = spec.clone();
                        chips_row.push(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .h(px(24.))
                                .rounded(px(12.))
                                .bg(rgb(PANEL_3))
                                .border_1()
                                .border_color(rgb(BORDER))
                                .child(label(b.bound.display(), TEXT, 10.5))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("rm-{spec2}")))
                                        .size(px(14.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(7.))
                                        .cursor_pointer()
                                        .text_color(rgb(FAINT))
                                        .hover(|d| d.bg(rgb(0x3A2A2A)).text_color(rgb(0xE58C8C)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this.run(
                                                "graphcraft_set_encoding",
                                                json!({
                                                    "visual_id": id,
                                                    "role": role_name,
                                                    "fields": keep
                                                }),
                                                cx,
                                            );
                                        }))
                                        .child("×"),
                                )
                                .into_any_element(),
                        );
                    }
                    if chips_row.is_empty() {
                        chips_row
                            .push(label("empty", FAINT, 10.0).px_2().py_1().into_any_element());
                    }
                    wells.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(label(role.label(), FAINT, 9.5))
                            .child(div().flex().flex_wrap().gap_1().children(chips_row))
                            .into_any_element(),
                    );
                }
                body.push(
                    div()
                        .px_3()
                        .pb_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(wells)
                        .into_any_element(),
                );

                // Format toggles
                let mut row1: Vec<AnyElement> = Vec::new();
                let labels_on = v.format.data_labels;
                let id = vid.clone();
                row1.push(
                    small_btn(if labels_on { "Labels ✓" } else { "Labels" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_visual_objects(
                                &id,
                                json!({"labels": {"show": !labels_on}}),
                                cx,
                            );
                        }))
                        .into_any_element(),
                );
                let grid = v.format.gridlines;
                let id = vid.clone();
                row1.push(
                    small_btn(if grid { "Grid ✓" } else { "Grid" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_visual_objects(
                                &id,
                                json!({"valueAxis": {"gridlines": !grid}}),
                                cx,
                            );
                        }))
                        .into_any_element(),
                );
                let legend = v.format.legend;
                let next = match legend {
                    LegendPosition::None => "top",
                    LegendPosition::Top => "right",
                    _ => "none",
                };
                let id = vid.clone();
                row1.push(
                    small_btn(format!("Legend · {}", legend_label(legend)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_visual_objects(
                                &id,
                                json!({"legend": {"position": next}}),
                                cx,
                            );
                        }))
                        .into_any_element(),
                );
                if matches!(
                    v.kind,
                    VisualKind::Column | VisualKind::Bar | VisualKind::Area
                ) {
                    let stacked = v.format.stacked;
                    let id = vid.clone();
                    row1.push(
                        small_btn(if stacked { "Stacked ✓" } else { "Stacked" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_visual_objects(
                                    &id,
                                    json!({"stacking": {"enabled": !stacked}}),
                                    cx,
                                );
                            }))
                            .into_any_element(),
                    );
                }
                body.push(
                    div()
                        .px_3()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(row1)
                        .into_any_element(),
                );

                // Sort + top N
                let mut row2: Vec<AnyElement> = Vec::new();
                let id = vid.clone();
                let sort_desc =
                    !matches!(v.format.sort, graphcraft_core::visual::SortMode::ValueAsc);
                row2.push(
                    small_btn(if sort_desc { "Value ↓" } else { "Value ↑" }).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.apply_visual_objects(
                                &id,
                                json!({"sort": {"mode": if sort_desc { "value_asc" } else { "value_desc" }}}),
                                cx,
                            );
                        }),
                    )
                    .into_any_element(),
                );
                let id = vid.clone();
                row2.push(
                    small_btn(format!(
                        "Top {}",
                        v.format
                            .top_n
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "all".into())
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = match this
                            .ws
                            .lock()
                            .unwrap()
                            .dashboard
                            .get(&id)
                            .and_then(|v| v.format.top_n)
                        {
                            None => 5,
                            Some(5) => 10,
                            Some(10) => 20,
                            _ => 0,
                        };
                        this.apply_visual_objects(
                            &id,
                            json!({"sort": {"topN": next, "others": next > 0}}),
                            cx,
                        );
                    }))
                    .into_any_element(),
                );
                let id = vid.clone();
                row2.push(
                    small_btn("Duplicate")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.run(
                                "graphcraft_duplicate_visual",
                                json!({ "visual_id": id }),
                                cx,
                            );
                        }))
                        .into_any_element(),
                );
                let id = vid.clone();
                row2.push(
                    small_btn("Delete")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.run(
                                "graphcraft_delete_visual",
                                json!({ "visual_id": id }),
                                cx,
                            );
                            this.selected = None;
                        }))
                        .into_any_element(),
                );
                body.push(
                    div()
                        .px_3()
                        .pt_2()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(row2)
                        .into_any_element(),
                );

                body.push(rule().into_any_element());
                body.push(self.audit_block(&findings).into_any_element());
                body.push(
                    div()
                        .p_3()
                        .child(label(
                            "Every change is logged with its tool and can be undone from the Agent feed.",
                            FAINT,
                            9.5,
                        ))
                        .into_any_element(),
                );
            }
        }

        div()
            .w(px(RIGHT_W))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .id("inspector")
                    .flex_1()
                    .overflow_scroll()
                    .children(body),
            )
            .into_any_element()
    }

    fn audit_block(&self, findings: &[graphcraft_core::audit::Finding]) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        if findings.is_empty() {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon_dot(MINT))
                    .child(label("Audit clean", MUTED, 10.5))
                    .into_any_element(),
            );
        }
        for f in findings {
            let color = match f.severity {
                graphcraft_core::audit::Severity::High => 0xE58C8C,
                graphcraft_core::audit::Severity::Medium => ACCENT,
                graphcraft_core::audit::Severity::Low => MUTED,
            };
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .py_1()
                    .child(div().mt(px(5.)).child(icon_dot(color)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(label(f.message.clone(), 0xC9D6CE, 10.5))
                            .child(label(f.code.clone(), FAINT, 9.0)),
                    )
                    .into_any_element(),
            );
        }
        div()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .child(label("Design audit", TEXT, 11.5).font_weight(FontWeight::SEMIBOLD))
            .children(rows)
            .into_any_element()
    }

    fn agent_panel(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut feed: Vec<AnyElement> = Vec::new();
        for line in self.feed.iter().rev().take(7).rev() {
            let color = match line.who.as_str() {
                "you" => 0xD6CBB4,
                "agent" => MINT,
                "error" => 0xE58C8C,
                _ => MUTED,
            };
            feed.push(
                div()
                    .flex()
                    .gap_2()
                    .py_0p5()
                    .child(
                        div()
                            .w(px(44.))
                            .text_size(px(9.5))
                            .text_color(rgb(FAINT))
                            .child(line.who.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(10.5))
                            .text_color(rgb(color))
                            .child(line.text.clone()),
                    )
                    .into_any_element(),
            );
        }

        let focus = self.agent_focus.is_focused(window);
        let mut suggestions: Vec<AnyElement> = Vec::new();
        for s in [
            "revenue by month as a line chart",
            "top 5 products by revenue",
            "show data labels",
            "audit the dashboard",
        ] {
            let text = s.to_string();
            suggestions.push(
                div()
                    .id(SharedString::from(format!("sug-{s}")))
                    .h(px(22.))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded(px(11.))
                    .bg(rgb(PANEL_2))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .text_size(px(10.))
                    .text_color(rgb(MUTED))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL_3)).text_color(rgb(TEXT)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.agent_input = text.clone();
                        this.submit_agent(cx);
                    }))
                    .child(s.to_string())
                    .into_any_element(),
            );
        }

        let connect_panel = if self.show_connect {
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| "graphcraft".into());
            div()
                .p_3()
                .rounded(px(8.))
                .bg(rgb(0x0B100E))
                .border_1()
                .border_color(rgb(BORDER))
                .flex()
                .flex_col()
                .gap_1()
                .child(label("Connect an agent", MINT, 10.5).font_weight(FontWeight::SEMIBOLD))
                .child(label("Claude Code / any MCP client (stdio):", MUTED, 9.5))
                .child(label(
                    format!("claude mcp add graphcraft -- \"{exe}\" mcp"),
                    0xD6CBB4,
                    9.5,
                ))
                .child(label(
                    format!("HTTP JSON-RPC: http://{}/mcp", self.mcp_http),
                    MUTED,
                    9.5,
                ))
                .child(label(
                    format!("TCP JSON lines: {}", self.mcp_tcp),
                    MUTED,
                    9.5,
                ))
                .child(label(
                    "The agent sees the same tools you use here; its edits appear live and are attributed in the feed.",
                    FAINT,
                    9.5,
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };

        div()
            .h(px(AGENT_H))
            .w_full()
            .flex()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .p_3()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon_dot(MINT))
                                    .child(
                                        label("Agent", TEXT, 12.0)
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(chip("local planner · offline", false)),
                            )
                            .child(
                                ghost_btn(if self.show_connect {
                                    "hide connect"
                                } else {
                                    "connect an agent"
                                })
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.show_connect = !this.show_connect;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .id("feed")
                            .flex_1()
                            .overflow_scroll()
                            .flex()
                            .flex_col()
                            .children(feed),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .track_focus(&self.agent_focus)
                                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                        let k = &ev.keystroke;
                                        if k.key == "backspace" {
                                            this.agent_input.pop();
                                        } else if k.key == "enter" {
                                            this.submit_agent(cx);
                                            return;
                                        } else if k.key == "escape" {
                                            this.agent_input.clear();
                                        } else if let Some(ch) = &k.key_char {
                                            if !k.modifiers.control && !k.modifiers.platform {
                                                this.agent_input.push_str(ch);
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            this.agent_focus.focus(window);
                                            cx.notify();
                                        }),
                                    )
                                    .child(text_field(
                                        &self.agent_input,
                                        "Ask for a chart, a change, or an audit…",
                                        focus,
                                        None,
                                    )),
                            )
                            .child(
                                btn("Send", true)
                                    .on_click(cx.listener(|this, _, _, cx| this.submit_agent(cx))),
                            ),
                    )
                    .into_any_element(),
            )
            .child(
                div()
                    .w(px(430.))
                    .flex()
                    .flex_col()
                    .p_3()
                    .gap_2()
                    .border_l_1()
                    .border_color(rgb(BORDER))
                    .child(label("Try", FAINT, 9.5))
                    .child(div().flex().flex_wrap().gap_1().children(suggestions))
                    .child(connect_panel)
                    .into_any_element(),
            )
            .into_any_element()
    }
}

fn legend_label(l: LegendPosition) -> &'static str {
    match l {
        LegendPosition::None => "off",
        LegendPosition::Top => "top",
        LegendPosition::Bottom => "bottom",
        LegendPosition::Left => "left",
        LegendPosition::Right => "right",
    }
}

fn rgb_str(hex: &str) -> gpui::Rgba {
    paint::color(hex)
}

impl Render for AppState {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hover_el = self.hover.as_ref().map(|h| {
            div()
                .absolute()
                .left(px(f32::from(h.at.x) + 14.0))
                .top(px(f32::from(h.at.y) + 16.0))
                .max_w(px(240.))
                .p_2()
                .rounded(px(6.))
                .bg(rgb(0x121916))
                .border_1()
                .border_color(rgb(0x33443B))
                .text_size(px(10.))
                .text_color(rgb(0xD6E2DA))
                .child(h.text.replace('\n', "  ·  "))
        });

        let viewport = window.viewport_size();
        let sf = window.scale_factor();
        let vw = f32::from(viewport.width) / sf;
        let vh = f32::from(viewport.height) / sf;

        let body = div()
            .flex()
            .flex_1()
            .overflow_hidden()
            .child(self.left_panel(window, cx))
            .child(self.canvas_panel(window, cx))
            .child(self.right_panel(cx));

        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .w(px(vw))
            .h(px(vh))
            .overflow_hidden()
            .bg(rgb(APP_BG))
            .text_color(rgb(TEXT))
            .font_family("Segoe UI")
            .child(self.top_bar(cx))
            .child(body)
            .child(self.agent_panel(window, cx));
        if let Some(h) = hover_el {
            root = root.child(h);
        }
        root
    }
}

pub fn open_window(ws: Arc<Mutex<Workspace>>, tcp: String, http: String, cx: &mut App) {
    let bounds = gpui::Bounds::centered(None, size(px(2000.), px(1200.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: true,
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(SharedString::from("GraphCraft")),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| {
            let tcp = tcp.clone();
            let http = http.clone();
            let ws = ws.clone();
            let state = cx.new(|cx| AppState::new(ws, tcp, http, window, cx));
            let _ = now_millis();
            state
        },
    )
    .expect("open GraphCraft window");
    cx.activate(true);
}
