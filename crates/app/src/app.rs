//! The GraphCraft window, shaped like Power BI Desktop: title strip, ribbon,
//! view rail, Filters / Visualizations / Fields panes, page tabs and a zoom
//! status bar. Every ribbon control dispatches a real action.

use crate::icons::{self, Icon};
use crate::paint::{self, View};
use crate::ui::*;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, Render, SharedString, Window,
    WindowBounds, WindowOptions, div, point, prelude::*, px, rgb, size,
};
use graphcraft_core::dashboard::Selection;
use graphcraft_core::dataset::FieldRef;
use graphcraft_core::query::Agg;
use graphcraft_core::scene::{Rect, Scene};
use graphcraft_core::theme::palette;
use graphcraft_core::tools;
use graphcraft_core::value::DataType;
use graphcraft_core::visual::{Bound, Format, LegendPosition, Role, SortMode, Visual, VisualKind};
use graphcraft_core::workspace::Workspace;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TITLE_H: f32 = 30.0;
const TABBAR_H: f32 = 30.0;
const RIBBON_H: f32 = 88.0;
const RAIL_W: f32 = 44.0;
const STATUS_H: f32 = 26.0;
const PAGE_TABS_H: f32 = 32.0;
const FILTERS_W: f32 = 206.0;
const VIZ_W: f32 = 286.0;
const FIELDS_W: f32 = 236.0;
const AGENT_H: f32 = 218.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RibbonTab {
    File,
    Home,
    Insert,
    Modeling,
    View,
    Help,
}

impl RibbonTab {
    fn label(self) -> &'static str {
        match self {
            RibbonTab::File => "File",
            RibbonTab::Home => "Home",
            RibbonTab::Insert => "Insert",
            RibbonTab::Modeling => "Modeling",
            RibbonTab::View => "View",
            RibbonTab::Help => "Help",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MainView {
    Report,
    Data,
    Model,
}

#[derive(Clone, Debug)]
enum Act {
    View(MainView),
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Painter,
    GetCsv,
    Transform,
    Refresh,
    Recent,
    NewVisual,
    TextBox,
    MoreVisuals,
    NewMeasure,
    QuickMeasure,
    NewColumn,
    DaxQuery,
    NewDateTable,
    AddBookmark,
    ApplyBookmark(String),
    Step(serde_json::Value),
    RemoveStep(usize),
    SetRelationship(usize, serde_json::Value),
    DeleteRelationship(usize),
    Publish,
    Copilot,
    AddPage,
    SetPage(usize),
    ManageRelationships,
    SortByColumn,
    EditInteractions,
    FormatPane,
    Theme(String),
    CycleTheme,
    Fit,
    ZoomIn,
    ZoomOut,
    ZoomTo(f32),
    ToggleFilters,
    ToggleFields,
    ToggleViz,
    ResetLayout,
    About,
    Shortcuts,
    McpSetup,
    Docs,
    OpenProject,
    SaveProject,
    SaveAs,
    ExportPng,
    ExportSvg,
    Exit,
    SetKind(VisualKind),
    AddKind(VisualKind),
    DuplicateVisual,
    DeleteVisual,
    AutoLayout,
    Audit,
    ClearSelection,
}

#[derive(Clone)]
struct Drag {
    id: String,
    mode: DragMode,
    start: (f32, f32),
    orig: Rect,
    changed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DragMode {
    Move,
    Resize,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModalKind {
    /// DAX measure (formula bar).
    Measure,
    /// Aggregation over one column, no DAX needed.
    QuickMeasure,
    /// DAX calculated column.
    Column,
    /// DAX query view: evaluate an expression and show the result.
    Query,
}

struct Modal {
    kind: ModalKind,
    name: String,
    agg: usize,
    column: Option<FieldRef>,
    focus: FocusHandle,
    expr: String,
    expr_focus: FocusHandle,
    table: Option<String>,
    result: String,
}

const AGGREGATIONS: &[(&str, Agg)] = &[
    ("Sum", Agg::Sum),
    ("Average", Agg::Avg),
    ("Count", Agg::Count),
    ("Distinct", Agg::CountDistinct),
    ("Min", Agg::Min),
    ("Max", Agg::Max),
    ("Median", Agg::Median),
];

#[derive(Clone, Copy)]
struct Frame {
    vw: f32,
    vh: f32,
    center_x: f32,
    center_y: f32,
    center_w: f32,
    center_h: f32,
}

pub struct AppState {
    ws: Arc<Mutex<Workspace>>,
    selected: Option<String>,
    hover: Option<Hover>,
    drag: Option<Drag>,
    scene: Option<std::sync::Arc<Scene>>,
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
    modal: Option<Modal>,
    mcp_tcp: String,
    mcp_http: String,
    show_connect: bool,
    show_agent: bool,
    ribbon: RibbonTab,
    view: MainView,
    active_role: Role,
    show_filters: bool,
    show_viz: bool,
    show_fields: bool,
    zoom: Option<f32>,
    clipboard: Option<Visual>,
    painter: Option<Format>,
    hint: String,
    status: String,
    expanded: Vec<String>,
    data_table: usize,
    recent: Vec<String>,
    modal_error: String,
    last_fit: f32,
    filter_open: Option<FieldRef>,
    data_column: Option<String>,
}

impl AppState {
    pub fn new(
        ws: Arc<Mutex<Workspace>>,
        mcp_tcp: String,
        mcp_http: String,
        start_copilot: bool,
        start_selected: Option<String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = Self {
            ws,
            selected: start_selected,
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
                text: "Ready. Build with the ribbon and panes, or ask Copilot. Every change is undoable and attributed."
                    .into(),
            }],
            agent_input: String::new(),
            agent_focus: cx.focus_handle(),
            search: String::new(),
            search_focus: cx.focus_handle(),
            modal: None,
            mcp_tcp,
            mcp_http,
            show_connect: false,
            show_agent: start_copilot,
            ribbon: RibbonTab::Home,
            view: MainView::Report,
            active_role: Role::Values,
            show_filters: true,
            show_viz: true,
            show_fields: true,
            zoom: None,
            clipboard: None,
            painter: None,
            hint: String::new(),
            status: "Ready".into(),
            expanded: vec![],
            data_table: 0,
            recent: vec![],
            modal_error: String::new(),
            last_fit: 0.55,
            filter_open: None,
            data_column: None,
        };
        // Screenshot / scripting flags: --view data|model, --dialog measure|column|dax|quick
        let argv: Vec<String> = std::env::args().collect();
        let flag = |name: &str| {
            argv.iter()
                .position(|a| a == name)
                .and_then(|i| argv.get(i + 1))
                .cloned()
        };
        let mut state = state;
        match flag("--view").as_deref() {
            Some("data") => state.view = MainView::Data,
            Some("model") => state.view = MainView::Model,
            _ => {}
        }
        if let Some(t) = flag("--table").and_then(|t| t.parse().ok()) {
            state.data_table = t;
        }
        state.data_column = flag("--column");
        if let Some(d) = flag("--dialog") {
            let kind = match d.as_str() {
                "column" => Some(ModalKind::Column),
                "dax" | "query" => Some(ModalKind::Query),
                "quick" => Some(ModalKind::QuickMeasure),
                "measure" => Some(ModalKind::Measure),
                _ => None,
            };
            if let Some(kind) = kind {
                state.modal = Some(Modal {
                    kind,
                    name: flag("--name").unwrap_or_default(),
                    agg: 0,
                    column: None,
                    focus: cx.focus_handle(),
                    expr: flag("--expr").unwrap_or_default(),
                    expr_focus: cx.focus_handle(),
                    table: flag("--home").or_else(|| Some("Sales".into())),
                    result: String::new(),
                });
                if kind == ModalKind::Query && argv.iter().any(|a| a == "--run") {
                    if let Some(m) = &mut state.modal {
                        let mut args = json!({ "expression": m.expr });
                        if let Some(g) = flag("--group-by") {
                            args["group_by"] = json!([g]);
                        }
                        let mut ws = state.ws.lock().unwrap();
                        m.result = match tools::call(&mut ws, "graphcraft_evaluate_dax", &args, "human") {
                            Ok(o) => o.text,
                            Err(e) => e,
                        };
                    }
                }
            }
        }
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

    fn feed_push(&mut self, who: &str, text: &str) {
        self.feed.push(FeedLine {
            who: who.into(),
            text: text.lines().take(5).collect::<Vec<_>>().join("\n"),
        });
        if self.feed.len() > 60 {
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
                self.status = o.text.lines().next().unwrap_or("Done").to_string();
                self.feed_push("you", &o.text);
                self.invalidate();
                cx.notify();
                Ok(o.text)
            }
            Err(e) => {
                self.status = e.clone();
                self.feed_push("error", &e);
                cx.notify();
                Err(e)
            }
        }
    }

    fn selected_visual(&self) -> Option<Visual> {
        let ws = self.ws.lock().unwrap();
        self.selected
            .as_ref()
            .and_then(|id| ws.dashboard.get(id).cloned())
    }

    // ---------------------------------------------------------------------
    // Actions
    // ---------------------------------------------------------------------

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::View(v) => {
                self.view = v;
                self.scene = None;
            }
            Act::Undo => {
                let _ = self.run("graphcraft_undo", json!({}), cx);
            }
            Act::Redo => {
                let _ = self.run("graphcraft_redo", json!({}), cx);
            }
            Act::Copy => {
                if let Some(v) = self.selected_visual() {
                    self.clipboard = Some(v);
                    self.status = "Visual copied".into();
                } else {
                    self.status = "Select a visual to copy".into();
                }
            }
            Act::Cut => {
                if let Some(v) = self.selected_visual() {
                    self.clipboard = Some(v.clone());
                    let _ = self.run("graphcraft_delete_visual", json!({ "visual_id": v.id }), cx);
                    self.selected = None;
                }
            }
            Act::Paste => {
                if let Some(c) = self.clipboard.clone() {
                    let mut new_id = String::new();
                    {
                        let mut ws = self.ws.lock().unwrap();
                        let _ =
                            ws.apply("human", "graphcraft_paste", "Pasted a visual", None, |w| {
                                let mut v = c.clone();
                                v.id = w.dashboard.new_id();
                                v.x += 24.0;
                                v.y += 24.0;
                                if v.y + v.h + 16.0 > w.dashboard.canvas_height {
                                    w.dashboard.canvas_height = v.y + v.h + 16.0;
                                }
                                new_id = v.id.clone();
                                w.dashboard.visuals.push(v);
                                Ok(())
                            });
                    }
                    self.selected = Some(new_id);
                    self.status = "Pasted".into();
                    self.invalidate();
                } else {
                    self.status = "Nothing to paste".into();
                }
            }
            Act::Painter => {
                if let Some(v) = self.selected_visual() {
                    self.painter = Some(v.format.clone());
                    self.status = "Format painter armed: click a visual to apply".into();
                } else {
                    self.status = "Select the source visual first".into();
                }
            }
            Act::GetCsv => self.open_csv(cx),
            Act::Transform => {
                self.view = MainView::Data;
                self.scene = None;
            }
            Act::Refresh => {
                self.scene = None;
                self.status = "Refreshed · data re-queried".into();
            }
            Act::Recent => {
                if self.recent.is_empty() {
                    self.open_csv(cx);
                } else {
                    self.status = format!("Recent sources: {}", self.recent.join(", "));
                    self.feed_push(
                        "system",
                        &format!("Recent CSV sources: {}", self.recent.join(", ")),
                    );
                }
            }
            Act::NewVisual => {
                let _ = self.run("graphcraft_add_visual", json!({ "kind": "column" }), cx);
            }
            Act::TextBox => {
                let _ = self.run(
                    "graphcraft_add_visual",
                    json!({ "kind": "text", "title": "Add your text here" }),
                    cx,
                );
            }
            Act::MoreVisuals => {
                self.show_viz = true;
                self.status = "Pick a visual in the Visualizations pane".into();
            }
            Act::NewMeasure => self.open_modal(ModalKind::Measure, window, cx),
            Act::QuickMeasure => self.open_modal(ModalKind::QuickMeasure, window, cx),
            Act::NewColumn => self.open_modal(ModalKind::Column, window, cx),
            Act::DaxQuery => self.open_modal(ModalKind::Query, window, cx),
            Act::NewDateTable => {
                // Date table from the first date column of the largest table.
                let from = {
                    let ws = self.ws.lock().unwrap();
                    let ds = ws.ds();
                    let mut tables: Vec<&graphcraft_core::dataset::Table> = ds.tables.iter().collect();
                    tables.sort_by_key(|t| std::cmp::Reverse(t.rows.len()));
                    tables.iter().find_map(|t| {
                        t.columns
                            .iter()
                            .find(|c| c.data_type.is_temporal())
                            .map(|c| format!("{}.{}", t.name, c.name))
                    })
                };
                match from {
                    Some(from) => {
                        let name = {
                            let ws = self.ws.lock().unwrap();
                            let mut n = "Dates".to_string();
                            let mut k = 2;
                            while ws.ds().table(&n).is_some() {
                                n = format!("Dates {k}");
                                k += 1;
                            }
                            n
                        };
                        let _ = self.run("graphcraft_create_date_table", json!({ "name": name, "from": from }), cx);
                    }
                    None => self.status = "No date column to build a date table from".into(),
                }
            }
            Act::AddBookmark => {
                let n = self.ws.lock().unwrap().dashboard.bookmarks.len() + 1;
                let _ = self.run("graphcraft_bookmark", json!({ "action": "save", "name": format!("Bookmark {n}") }), cx);
            }
            Act::ApplyBookmark(name) => {
                let _ = self.run("graphcraft_bookmark", json!({ "action": "apply", "name": name }), cx);
                self.selected = None;
            }
            Act::Step(step) => {
                let table = self.data_table_name();
                let _ = self.run("graphcraft_transform_table", json!({ "table": table, "step": step }), cx);
            }
            Act::RemoveStep(i) => {
                let table = self.data_table_name();
                let _ = self.run("graphcraft_remove_step", json!({ "table": table, "index": i }), cx);
            }
            Act::SetRelationship(i, mut patch) => {
                patch["index"] = json!(i);
                let _ = self.run("graphcraft_set_relationship", patch, cx);
            }
            Act::DeleteRelationship(i) => {
                let _ = self.run("graphcraft_delete_relationship", json!({ "index": i }), cx);
            }
            Act::Publish => self.export_png(cx),
            Act::Copilot => {
                self.show_agent = !self.show_agent;
                if self.show_agent {
                    self.agent_focus.focus(window);
                }
            }
            Act::AddPage => {
                let name = format!("Page {}", self.page_count() + 1);
                let _ = self.run("graphcraft_add_page", json!({ "name": name }), cx);
                self.selected = None;
                self.scene = None;
            }
            Act::SetPage(i) => {
                let _ = self.run("graphcraft_set_page", json!({ "index": i }), cx);
                self.selected = None;
                self.scene = None;
            }
            Act::ManageRelationships => {
                self.view = MainView::Model;
                self.status = "Model view · relationships are drawn between tables".into();
            }
            Act::SortByColumn => self.sort_by_column(cx),
            Act::EditInteractions => {
                let enabled = {
                    let ws = self.ws.lock().unwrap();
                    ws.dashboard.cross_filter_enabled
                };
                let _ = self.run(
                    "graphcraft_set_cross_filter",
                    json!({ "enabled": !enabled }),
                    cx,
                );
            }
            Act::FormatPane => {
                self.show_viz = true;
                self.status = "Format and field wells are in the Visualizations pane".into();
            }
            Act::Theme(name) => {
                let _ = self.run("graphcraft_set_theme", json!({ "theme": name }), cx);
            }
            Act::CycleTheme => {
                let current = {
                    let ws = self.ws.lock().unwrap();
                    ws.dashboard.theme.clone()
                };
                let names = graphcraft_core::theme::palette_names();
                let idx = names
                    .iter()
                    .position(|n| n.eq_ignore_ascii_case(&current))
                    .unwrap_or(0);
                let next = names[(idx + 1) % names.len()].to_string();
                let _ = self.run("graphcraft_set_theme", json!({ "theme": next }), cx);
            }
            Act::Fit => self.zoom = None,
            Act::ZoomIn => self.zoom_by(0.1),
            Act::ZoomOut => self.zoom_by(-0.1),
            Act::ZoomTo(v) => self.zoom = Some(v.clamp(0.3, 2.0)),
            Act::ToggleFilters => self.show_filters = !self.show_filters,
            Act::ToggleFields => self.show_fields = !self.show_fields,
            Act::ToggleViz => self.show_viz = !self.show_viz,
            Act::ResetLayout => {
                self.show_filters = true;
                self.show_viz = true;
                self.show_fields = true;
                self.zoom = None;
                self.view = MainView::Report;
                self.status = "Layout reset".into();
            }
            Act::About => {
                self.status = "GraphCraft 0.1.0 · agent native data visualisation".into();
                self.feed_push(
                    "system",
                    "GraphCraft 0.1.0 · Rust + GPUI · MCP at /mcp and stdio",
                );
            }
            Act::Shortcuts => {
                self.show_agent = true;
                self.feed_push(
                    "system",
                    "Click a visual to select · click a mark to cross-filter · drag a title to move · drag the corner to resize · every change is undoable",
                );
            }
            Act::McpSetup => {
                self.show_agent = true;
                self.show_connect = true;
            }
            Act::Docs => {
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", "README.md"])
                    .spawn();
                self.status = "Opened README.md".into();
            }
            Act::OpenProject => self.open_project(cx),
            Act::SaveProject => self.save_project(false, cx),
            Act::SaveAs => self.save_project(true, cx),
            Act::ExportPng => self.export_png(cx),
            Act::ExportSvg => self.export_svg(cx),
            Act::Exit => cx.quit(),
            Act::SetKind(kind) => {
                if let Some(id) = self.selected.clone() {
                    let _ = self.run(
                        "graphcraft_set_visual_kind",
                        json!({ "visual_id": id, "kind": kind.slug() }),
                        cx,
                    );
                } else {
                    let _ = self.run("graphcraft_add_visual", json!({ "kind": kind.slug() }), cx);
                }
            }
            Act::AddKind(kind) => {
                let _ = self.run("graphcraft_add_visual", json!({ "kind": kind.slug() }), cx);
            }
            Act::DuplicateVisual => {
                if let Some(id) = self.selected.clone() {
                    let _ = self.run(
                        "graphcraft_duplicate_visual",
                        json!({ "visual_id": id }),
                        cx,
                    );
                }
            }
            Act::DeleteVisual => {
                if let Some(id) = self.selected.clone() {
                    let _ = self.run("graphcraft_delete_visual", json!({ "visual_id": id }), cx);
                    self.selected = None;
                }
            }
            Act::AutoLayout => {
                let _ = self.run("graphcraft_auto_layout", json!({}), cx);
            }
            Act::Audit => {
                self.show_agent = true;
                let out = self.run("graphcraft_audit", json!({}), cx);
                if let Ok(text) = out {
                    self.feed_push("agent", &text);
                }
            }
            Act::ClearSelection => {
                let _ = self.run("graphcraft_clear_selection", json!({}), cx);
            }
        }
        cx.notify();
    }

    fn zoom_by(&mut self, delta: f32) {
        let base = self.zoom.unwrap_or(self.last_fit.max(0.3));
        self.zoom = Some((base + delta).clamp(0.3, 2.0));
    }

    fn sort_by_column(&mut self, cx: &mut Context<Self>) {
        let Some(v) = self.selected_visual() else {
            self.status = "Select a visual first".into();
            return;
        };
        let Some(field) = v.bindings_of(Role::Category).find_map(|b| match &b.bound {
            Bound::Field { field } => Some(field.clone()),
            _ => None,
        }) else {
            self.status = "That visual has no category field".into();
            return;
        };
        let ds = {
            let ws = self.ws.lock().unwrap();
            ws.ds().clone()
        };
        let candidates = [
            format!("{} Index", field.column),
            format!("{} Order", field.column),
            "Month Index".to_string(),
            "Date".to_string(),
        ];
        let found = candidates.iter().find_map(|name| {
            let f = FieldRef::new(&field.table, name);
            ds.column(&f).map(|_| f)
        });
        match found {
            Some(sort_field) => {
                let _ = self.run(
                    "graphcraft_set_format",
                    json!({
                        "visual_id": v.id,
                        "objects": { "sort": { "mode": "category_asc", "byField": sort_field.query_ref() } }
                    }),
                    cx,
                );
            }
            None => {
                self.status = format!(
                    "No sort column found for {} (looked for \"{} Index\")",
                    field.column, field.column
                );
            }
        }
    }

    fn page_count(&self) -> usize {
        self.ws.lock().unwrap().dashboard.items.len()
    }

    fn data_table_name(&self) -> String {
        let ws = self.ws.lock().unwrap();
        let ds = ws.ds();
        ds.tables
            .get(self.data_table.min(ds.tables.len().saturating_sub(1)))
            .map(|t| t.name.clone())
            .unwrap_or_default()
    }

    fn open_modal(&mut self, kind: ModalKind, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        let expr_focus = cx.focus_handle();
        let table = {
            let ws = self.ws.lock().unwrap();
            let ds = ws.ds();
            match kind {
                ModalKind::Column => ds.tables.get(self.data_table.min(ds.tables.len().saturating_sub(1))),
                _ => ds.tables.iter().max_by_key(|t| t.rows.len()),
            }
            .map(|t| t.name.clone())
        };
        self.modal = Some(Modal {
            kind,
            name: String::new(),
            agg: 0,
            column: None,
            focus: focus.clone(),
            expr: String::new(),
            expr_focus: expr_focus.clone(),
            table,
            result: String::new(),
        });
        self.modal_error.clear();
        if kind == ModalKind::Query {
            expr_focus.focus(window);
        } else {
            focus.focus(window);
        }
        cx.notify();
    }

    fn submit_measure(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        if modal.kind != ModalKind::QuickMeasure {
            self.submit_formula(modal, cx);
            return;
        }
        let Some(column) = modal.column.clone() else {
            self.modal_error = "Choose a numeric column".into();
            self.modal = Some(modal);
            return;
        };
        if modal.name.trim().is_empty() {
            self.modal_error = "Give the measure a name".into();
            self.modal = Some(modal);
            return;
        }
        let agg = AGGREGATIONS
            .get(modal.agg)
            .map(|(_, a)| *a)
            .unwrap_or(Agg::Sum);
        let table = column.table.clone();
        let _ = self.run(
            "graphcraft_create_measure",
            json!({
                "name": modal.name.trim(),
                "table": table,
                "column": column.query_ref(),
                "agg": match agg {
                    Agg::Sum => "sum", Agg::Avg => "avg", Agg::Min => "min",
                    Agg::Max => "max", Agg::Count => "count",
                    Agg::CountDistinct => "count_distinct", Agg::Median => "median",
                }
            }),
            cx,
        );
        cx.notify();
    }

    /// DAX measure, calculated column or DAX query from the formula editor.
    fn submit_formula(&mut self, mut modal: Modal, cx: &mut Context<Self>) {
        let expr = modal.expr.trim().to_string();
        let name = modal.name.trim().to_string();
        if expr.is_empty() {
            self.modal_error = "Write a DAX expression".into();
            self.modal = Some(modal);
            return;
        }
        if modal.kind != ModalKind::Query && name.is_empty() {
            self.modal_error = "Give it a name".into();
            self.modal = Some(modal);
            return;
        }
        let table = modal.table.clone().unwrap_or_default();
        let (tool, args) = match modal.kind {
            ModalKind::Measure => ("graphcraft_create_measure", json!({ "name": name, "table": table, "expression": expr })),
            ModalKind::Column => ("graphcraft_add_calculated_column", json!({ "name": name, "table": table, "expression": expr })),
            _ => ("graphcraft_evaluate_dax", json!({ "expression": expr })),
        };
        match self.run(tool, args, cx) {
            Ok(text) => {
                self.modal_error.clear();
                if modal.kind == ModalKind::Query {
                    modal.result = text;
                    self.modal = Some(modal);
                }
            }
            Err(e) => {
                self.modal_error = e;
                self.modal = Some(modal);
            }
        }
        cx.notify();
    }

    fn open_project(&mut self, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("GraphCraft project", &["json"])
            .pick_file()
        else {
            return;
        };
        if self
            .run(
                "graphcraft_open",
                json!({ "path": path.to_string_lossy() }),
                cx,
            )
            .is_ok()
        {
            self.selected = None;
            self.scene = None;
        }
    }

    fn save_project(&mut self, save_as: bool, cx: &mut Context<Self>) {
        let existing = {
            let ws = self.ws.lock().unwrap();
            ws.path().map(|p| p.to_string())
        };
        let path = if !save_as { existing } else { None };
        let path = match path {
            Some(p) => p,
            None => {
                let Some(p) = rfd::FileDialog::new()
                    .add_filter("GraphCraft project", &["json"])
                    .set_file_name("graphcraft.json")
                    .save_file()
                else {
                    return;
                };
                p.to_string_lossy().to_string()
            }
        };
        let _ = self.run("graphcraft_save", json!({ "path": path }), cx);
    }

    fn open_csv(&mut self, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("CSV", &["csv", "tsv", "txt"])
            .set_title("Get data")
            .pick_file()
        else {
            return;
        };
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("CSV")
            .to_string();
        let p = path.to_string_lossy().to_string();
        self.recent.push(p.clone());
        if self.recent.len() > 5 {
            self.recent.remove(0);
        }
        if self
            .run(
                "graphcraft_load_csv",
                json!({ "path": p, "name": name }),
                cx,
            )
            .is_ok()
        {
            let (cat, num) = {
                let ws = self.ws.lock().unwrap();
                let ds = ws.ds();
                let table = ds.tables.first();
                let cat = table.and_then(|t| {
                    t.columns
                        .iter()
                        .find(|c| matches!(c.data_type, DataType::Text))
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

    fn export_png(&mut self, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("graphcraft.png")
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

    fn export_svg(&mut self, cx: &mut Context<Self>) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("SVG", &["svg"])
            .set_file_name("graphcraft.svg")
            .save_file()
        else {
            return;
        };
        let _ = self.run(
            "graphcraft_export",
            json!({ "path": path.to_string_lossy(), "format": "svg" }),
            cx,
        );
    }

    fn add_field(&mut self, spec: String, measure: bool, cx: &mut Context<Self>) {
        let role = if measure {
            Role::Values
        } else {
            self.active_role
        };
        if let Some(id) = self.selected.clone() {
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
                json!({ "visual_id": id, "role": role.label().to_lowercase(), "fields": fields }),
                cx,
            );
        } else {
            let kind = if measure { "card" } else { "table" };
            let role_name = if measure { "values" } else { "category" };
            let _ = self.run(
                "graphcraft_create_visual",
                json!({
                    "kind": kind,
                    "title": spec.split('.').last().unwrap_or(&spec),
                    "fields": { role_name: [spec] }
                }),
                cx,
            );
        }
    }

    fn apply_objects(&mut self, id: &str, objects: serde_json::Value, cx: &mut Context<Self>) {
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
        self.feed_push("you", &text);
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
            Ok(o) => {
                self.status = o.text.lines().next().unwrap_or("Done").to_string();
                self.feed_push("agent", &o.text);
            }
            Err(e) => {
                self.status = e.clone();
                self.feed_push("error", &e);
            }
        }
        self.invalidate();
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // Canvas
    // ---------------------------------------------------------------------

    fn ensure_scene(&mut self, width: f32, height: f32) -> std::sync::Arc<Scene> {
        let (rev, sel) = {
            let ws = self.ws.lock().unwrap();
            let sel = ws
                .dashboard
                .selection
                .as_ref()
                .map(|s| format!("{}|{}", s.source_visual, s.values.join(",")))
                .unwrap_or_default();
            (ws.revision, sel)
        };
        let stale = self.scene.is_none()
            || rev != self.scene_rev
            || sel != self.scene_sel
            || (width - self.scene_size.0).abs() > 0.5
            || (height - self.scene_size.1).abs() > 0.5;
        if stale {
            let ws = self.ws.lock().unwrap();
            self.scene = Some(std::sync::Arc::new(ws.scene(width, height)));
            self.scene_rev = rev;
            self.scene_sel = sel;
            self.scene_size = (width, height);
        }
        self.scene
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(Scene::new(width, height, "#fff")))
    }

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

        if let (Some(fmt), Some(v)) = (self.painter.clone(), visual.clone()) {
            let id = v.id.clone();
            let mut ws = self.ws.lock().unwrap();
            let _ = ws.apply(
                "human",
                "graphcraft_format_painter",
                "Applied format from the painter",
                None,
                |w| {
                    if let Some(target) = w.dashboard.get_mut(&id) {
                        target.format = fmt.clone();
                    }
                    Ok(())
                },
            );
            drop(ws);
            self.painter = None;
            self.selected = Some(id);
            self.invalidate();
            cx.notify();
            return;
        }

        if let Some(v) = visual {
            self.selected = Some(v.id.clone());
            let near_corner = (p.x - (v.x + v.w)).abs() < 14.0 && (p.y - (v.y + v.h)).abs() < 14.0;
            let on_title = v.kind == VisualKind::Text || p.y - v.y < 30.0;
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
            } else if let Some(h) = hit.filter(|h| h.visual_id == v.id) {
                if v.kind == VisualKind::Slicer {
                    // Slicer: toggle the value; the slicer filters the page.
                    if let Some(cat) = h.category {
                        let id = v.id.clone();
                        let _ = self.ws.lock().unwrap().apply(
                            "human",
                            "graphcraft_set_slicer",
                            format!("Toggled slicer value {cat}"),
                            None,
                            |w| {
                                if let Some(s) = w.dashboard.get_mut(&id) {
                                    let vals = &mut s.format.slicer_values;
                                    if let Some(i) = vals.iter().position(|x| x.eq_ignore_ascii_case(&cat)) {
                                        vals.remove(i);
                                    } else {
                                        vals.push(cat.clone());
                                    }
                                }
                                Ok(())
                            },
                        );
                        self.scene = None;
                    }
                } else if let Some((level, cat)) = v
                    .drill_level()
                    .filter(|l| l + 1 < v.category_fields().len())
                    .zip(h.category.clone())
                {
                    // Hierarchy: clicking a member drills into it.
                    let id = v.id.clone();
                    let _ = self.ws.lock().unwrap().apply(
                        "human",
                        "graphcraft_drill",
                        format!("Drilled into {cat}"),
                        None,
                        |w| {
                            if let Some(s) = w.dashboard.get_mut(&id) {
                                s.format.drill_path.truncate(level);
                                s.format.drill_path.push(cat.clone());
                            }
                            Ok(())
                        },
                    );
                    self.scene = None;
                } else if let Some(cat) = h.category {
                    let field = v.bindings_of(Role::Category).find_map(|b| match &b.bound {
                        Bound::Field { field } => Some(field.clone()),
                        _ => None,
                    });
                    if let Some(field) = field {
                        let sel = Selection {
                            source_visual: v.id.clone(),
                            table: field.table,
                            column: field.column,
                            values: vec![cat],
                        };
                        self.ws.lock().unwrap().set_selection(Some(sel));
                        self.scene = None;
                    }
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
                            lines.push(format!("category: {c}"));
                        }
                        if let Some(s) = &h.series {
                            if h.category.is_some() {
                                lines.push(format!("series: {s}"));
                            }
                        }
                        if let Some(v) = h.value {
                            lines.push(graphcraft_core::value::format_compact(v));
                        }
                        for (k, v) in &h.extra {
                            lines.push(format!("{k}: {v}"));
                        }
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
    // Layout
    // ---------------------------------------------------------------------

    fn frame(&self, window: &Window) -> Frame {
        let viewport = window.viewport_size();
        let sf = window.scale_factor();
        let vw = f32::from(viewport.width) / sf;
        let vh = f32::from(viewport.height) / sf;
        let panes = RAIL_W
            + if self.show_filters { FILTERS_W } else { 0.0 }
            + if self.show_viz { VIZ_W } else { 0.0 }
            + if self.show_fields { FIELDS_W } else { 0.0 };
        let center_y = TITLE_H + TABBAR_H + RIBBON_H;
        let center_h =
            vh - center_y - PAGE_TABS_H - STATUS_H - if self.show_agent { AGENT_H } else { 0.0 };
        Frame {
            vw,
            vh,
            center_x: RAIL_W,
            center_y,
            center_w: (vw - panes).max(320.0),
            center_h: center_h.max(240.0),
        }
    }

    // ---------------------------------------------------------------------
    // Chrome
    // ---------------------------------------------------------------------

    fn rbtn(
        &self,
        id: &'static str,
        icon: Icon,
        label: &'static str,
        act: Act,
        enabled: bool,
        active: bool,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = hint.to_string();
        let inner = div()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(5.))
            .gap(px(3.))
            .child(icons::icon(
                icon,
                22.0,
                if enabled { icons::CHARCOAL } else { 0xC8C6C4 },
            ))
            .child(
                div()
                    .line_height(px(11.))
                    .text_align(gpui::TextAlign::Center)
                    .child(label),
            );
        let mut d = div()
            .id(SharedString::from(format!(
                "rb-{}-{}",
                self.ribbon.label(),
                id
            )))
            .h(px(62.))
            .w(px(56.))
            .flex()
            .justify_center()
            .rounded(px(2.))
            .text_size(px(10.))
            .text_color(rgb(if enabled { TEXT } else { 0xB3B0AD }));
        if active {
            d = d.bg(rgb(ACTIVE));
        }
        if enabled {
            d = d
                .cursor(gpui::CursorStyle::PointingHand)
                .hover(|x| x.bg(rgb(HOVER)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.act(act.clone(), window, cx);
                }))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.hint = hover.clone();
                    } else if this.hint == hover {
                        this.hint.clear();
                    }
                    cx.notify();
                }));
        } else {
            d = d.opacity(0.55).cursor(gpui::CursorStyle::Arrow);
        }
        d.child(inner).into_any_element()
    }

    fn group(label: &'static str, children: Vec<AnyElement>) -> AnyElement {
        div()
            .h(px(RIBBON_H - 6.0))
            .flex()
            .flex_col()
            .justify_between()
            .child(div().flex().items_start().gap(px(1.)).children(children))
            .child(
                div()
                    .w_full()
                    .text_size(px(9.5))
                    .text_color(rgb(FAINT))
                    .text_align(gpui::TextAlign::Center)
                    .child(label),
            )
            .into_any_element()
    }

    fn ribbon(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut tabs: Vec<AnyElement> = Vec::new();
        for t in [
            RibbonTab::File,
            RibbonTab::Home,
            RibbonTab::Insert,
            RibbonTab::Modeling,
            RibbonTab::View,
            RibbonTab::Help,
        ] {
            tabs.push(
                tab(format!("tab-{}", t.label()), t.label(), self.ribbon == t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ribbon = t;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        tabs.push(
            div()
                .flex_1()
                .text_size(px(11.))
                .text_color(rgb(0xB3B0AD))
                .px_3()
                .flex()
                .items_center()
                .child("External Tools")
                .into_any_element(),
        );

        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(TABBAR_H))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(1.))
                    .bg(rgb(RIBBON))
                    .children(tabs),
            )
            .child(
                div()
                    .h(px(RIBBON_H))
                    .px(px(6.))
                    .flex()
                    .items_start()
                    .gap(px(1.))
                    .bg(rgb(RIBBON_ALT))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .children(self.ribbon_content(cx)),
            )
            .into_any_element()
    }

    fn ribbon_content(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = Vec::new();
        match self.ribbon {
            RibbonTab::Home => {
                out.push(Self::group(
                    "Clipboard",
                    vec![
                        self.rbtn(
                            "paste",
                            Icon::Paste,
                            "Paste",
                            Act::Paste,
                            true,
                            false,
                            "Paste the copied visual",
                            cx,
                        ),
                        self.rbtn(
                            "cut",
                            Icon::Cut,
                            "Cut",
                            Act::Cut,
                            true,
                            false,
                            "Cut the selected visual",
                            cx,
                        ),
                        self.rbtn(
                            "copy",
                            Icon::Copy,
                            "Copy",
                            Act::Copy,
                            true,
                            false,
                            "Copy the selected visual",
                            cx,
                        ),
                        self.rbtn(
                            "painter",
                            Icon::Painter,
                            "Format painter",
                            Act::Painter,
                            true,
                            false,
                            "Copy formatting, then click a target visual",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Data",
                    vec![
                        self.rbtn(
                            "getdata",
                            Icon::Database,
                            "Get data",
                            Act::GetCsv,
                            true,
                            false,
                            "Load a CSV as a dataset",
                            cx,
                        ),
                        self.rbtn(
                            "excel",
                            Icon::Excel,
                            "Excel workbook",
                            Act::GetCsv,
                            false,
                            false,
                            "Excel workbooks are not supported in this build",
                            cx,
                        ),
                        self.rbtn(
                            "dataverse",
                            Icon::Dataverse,
                            "Dataverse",
                            Act::GetCsv,
                            false,
                            false,
                            "Connectors are not in this build; use Get data (CSV)",
                            cx,
                        ),
                        self.rbtn(
                            "sql",
                            Icon::Server,
                            "SQL Server",
                            Act::GetCsv,
                            false,
                            false,
                            "SQL Server is not in this build",
                            cx,
                        ),
                        self.rbtn(
                            "enterdata",
                            Icon::EnterData,
                            "Enter data",
                            Act::GetCsv,
                            false,
                            false,
                            "Use Get data (CSV) to enter tabular data",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Queries",
                    vec![
                        self.rbtn(
                            "transform",
                            Icon::Transform,
                            "Transform data",
                            Act::Transform,
                            true,
                            false,
                            "Open the Data view to inspect rows",
                            cx,
                        ),
                        self.rbtn(
                            "refresh",
                            Icon::Refresh,
                            "Refresh",
                            Act::Refresh,
                            true,
                            false,
                            "Re-run every visual query",
                            cx,
                        ),
                        self.rbtn(
                            "recent",
                            Icon::Recent,
                            "Recent sources",
                            Act::Recent,
                            true,
                            false,
                            "Reopen the most recent CSV",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Insert",
                    vec![
                        self.rbtn(
                            "newvisual",
                            Icon::NewVisual,
                            "New visual",
                            Act::NewVisual,
                            true,
                            false,
                            "Add an empty column chart",
                            cx,
                        ),
                        self.rbtn(
                            "textbox",
                            Icon::Text,
                            "Text box",
                            Act::TextBox,
                            true,
                            false,
                            "Add a text box to the page",
                            cx,
                        ),
                        self.rbtn(
                            "morevisuals",
                            Icon::MoreVisuals,
                            "More visuals",
                            Act::MoreVisuals,
                            true,
                            false,
                            "Open the Visualizations gallery",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Calculations",
                    vec![
                        self.rbtn(
                            "newmeasure",
                            Icon::Measure,
                            "New measure",
                            Act::NewMeasure,
                            true,
                            false,
                            "Create a measure from a column and an aggregation",
                            cx,
                        ),
                        self.rbtn(
                            "quickmeasure",
                            Icon::QuickMeasure,
                            "Quick measure",
                            Act::QuickMeasure,
                            true,
                            false,
                            "Aggregate one column without writing DAX",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Sensitivity",
                    vec![self.rbtn(
                        "sensitivity",
                        Icon::Sensitivity,
                        "Sensitivity",
                        Act::About,
                        false,
                        false,
                        "Sensitivity labels are not in this build",
                        cx,
                    )],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Share",
                    vec![self.rbtn(
                        "publish",
                        Icon::Publish,
                        "Publish",
                        Act::Publish,
                        true,
                        false,
                        "Export the dashboard as a PNG",
                        cx,
                    )],
                ));
                out.push(div().flex_1().into_any_element());
                out.push(Self::group(
                    "Copilot",
                    vec![self.rbtn(
                        "copilot",
                        Icon::Sparkle,
                        "Copilot",
                        Act::Copilot,
                        true,
                        self.show_agent,
                        "Open the agent console (MCP + local planner)",
                        cx,
                    )],
                ));
            }
            RibbonTab::Insert => {
                out.push(Self::group(
                    "Visuals",
                    vec![
                        self.rbtn(
                            "add-column",
                            Icon::Chart(VisualKind::Column),
                            "Column",
                            Act::AddKind(VisualKind::Column),
                            true,
                            false,
                            "Add a column chart",
                            cx,
                        ),
                        self.rbtn(
                            "add-bar",
                            Icon::Chart(VisualKind::Bar),
                            "Bar",
                            Act::AddKind(VisualKind::Bar),
                            true,
                            false,
                            "Add a bar chart",
                            cx,
                        ),
                        self.rbtn(
                            "add-line",
                            Icon::Chart(VisualKind::Line),
                            "Line",
                            Act::AddKind(VisualKind::Line),
                            true,
                            false,
                            "Add a line chart",
                            cx,
                        ),
                        self.rbtn(
                            "add-pie",
                            Icon::Chart(VisualKind::Pie),
                            "Pie",
                            Act::AddKind(VisualKind::Pie),
                            true,
                            false,
                            "Add a pie chart",
                            cx,
                        ),
                        self.rbtn(
                            "add-table",
                            Icon::Chart(VisualKind::Table),
                            "Table",
                            Act::AddKind(VisualKind::Table),
                            true,
                            false,
                            "Add a table",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Text",
                    vec![
                        self.rbtn(
                            "insert-text",
                            Icon::Text,
                            "Text box",
                            Act::TextBox,
                            true,
                            false,
                            "Add a text box",
                            cx,
                        ),
                        self.rbtn(
                            "insert-image",
                            Icon::Image,
                            "Image",
                            Act::TextBox,
                            false,
                            false,
                            "Images are not in this build",
                            cx,
                        ),
                        self.rbtn(
                            "insert-shapes",
                            Icon::Shapes,
                            "Shapes",
                            Act::TextBox,
                            false,
                            false,
                            "Shapes are not in this build",
                            cx,
                        ),
                        self.rbtn(
                            "insert-button",
                            Icon::Button,
                            "Buttons",
                            Act::TextBox,
                            false,
                            false,
                            "Buttons are not in this build",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Pages",
                    vec![self.rbtn(
                        "insert-page",
                        Icon::Page,
                        "New page",
                        Act::AddPage,
                        true,
                        false,
                        "Add a report page",
                        cx,
                    )],
                ));
                out.push(div().flex_1().into_any_element());
                out.push(Self::group(
                    "Copilot",
                    vec![self.rbtn(
                        "copilot-insert",
                        Icon::Sparkle,
                        "Copilot",
                        Act::Copilot,
                        true,
                        self.show_agent,
                        "Open the agent console",
                        cx,
                    )],
                ));
            }
            RibbonTab::Modeling => {
                out.push(Self::group(
                    "Relationships",
                    vec![self.rbtn(
                        "relationships",
                        Icon::Relationships,
                        "Manage relationships",
                        Act::ManageRelationships,
                        true,
                        false,
                        "Open the model view",
                        cx,
                    )],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Calculations",
                    vec![
                        self.rbtn(
                            "model-measure",
                            Icon::Measure,
                            "New measure",
                            Act::NewMeasure,
                            true,
                            false,
                            "Create a measure",
                            cx,
                        ),
                        self.rbtn(
                            "model-quick",
                            Icon::Measure,
                            "Quick measure",
                            Act::QuickMeasure,
                            true,
                            false,
                            "Aggregate one column without writing DAX",
                            cx,
                        ),
                        self.rbtn(
                            "model-column",
                            Icon::Grid,
                            "New column",
                            Act::NewColumn,
                            true,
                            false,
                            "Add a DAX calculated column (row context, RELATED)",
                            cx,
                        ),
                        self.rbtn(
                            "model-table",
                            Icon::DataView,
                            "New date table",
                            Act::NewDateTable,
                            true,
                            false,
                            "Generate a marked date table and relate it, for time intelligence",
                            cx,
                        ),
                        self.rbtn(
                            "model-dax",
                            Icon::Search,
                            "DAX query",
                            Act::DaxQuery,
                            true,
                            false,
                            "Evaluate any DAX expression against the model",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Sort",
                    vec![self.rbtn(
                        "sort-column",
                        Icon::Sort,
                        "Sort by column",
                        Act::SortByColumn,
                        true,
                        false,
                        "Sort a category by another column, e.g. Month by Month Index",
                        cx,
                    )],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Format",
                    vec![
                        self.rbtn(
                            "model-theme",
                            Icon::Theme,
                            "Theme",
                            Act::CycleTheme,
                            true,
                            false,
                            "Cycle the report palette",
                            cx,
                        ),
                        self.rbtn(
                            "model-format",
                            Icon::Grid,
                            "Format",
                            Act::FormatPane,
                            true,
                            false,
                            "Open the Visualizations pane",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Filters",
                    vec![self.rbtn(
                        "interactions",
                        Icon::Interactions,
                        "Edit interactions",
                        Act::EditInteractions,
                        true,
                        false,
                        "Toggle cross-filter highlighting",
                        cx,
                    )],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Data",
                    vec![self.rbtn(
                        "model-refresh",
                        Icon::Refresh,
                        "Refresh",
                        Act::Refresh,
                        true,
                        false,
                        "Re-run every visual query",
                        cx,
                    )],
                ));
            }
            RibbonTab::View => {
                let current = {
                    let ws = self.ws.lock().unwrap();
                    ws.dashboard.theme.clone()
                };
                let mut swatches: Vec<AnyElement> = Vec::new();
                for name in graphcraft_core::theme::palette_names() {
                    let first = palette(name)
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "#888".into());
                    let active = name.eq_ignore_ascii_case(&current);
                    let n = name.to_string();
                    swatches.push(
                        div()
                            .id(SharedString::from(format!("swatch-{name}")))
                            .h(px(62.))
                            .w(px(40.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.))
                            .pt(px(6.))
                            .rounded(px(3.))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .when(active, |d| d.bg(rgb(ACTIVE)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.act(Act::Theme(n.clone()), window, cx);
                            }))
                            .child(div().size(px(16.)).rounded(px(8.)).bg(paint::color(&first)))
                            .child(
                                div()
                                    .text_size(px(8.5))
                                    .text_color(rgb(MUTED))
                                    .child(name.to_string()),
                            )
                            .into_any_element(),
                    );
                }
                out.push(Self::group("Themes", swatches));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Page view",
                    vec![
                        self.rbtn(
                            "fit",
                            Icon::Fit,
                            "Fit to page",
                            Act::Fit,
                            true,
                            self.zoom.is_none(),
                            "Scale the page to the window",
                            cx,
                        ),
                        self.rbtn(
                            "zoom50",
                            Icon::ZoomOut,
                            "50%",
                            Act::ZoomTo(0.5),
                            true,
                            false,
                            "Zoom to 50%",
                            cx,
                        ),
                        self.rbtn(
                            "zoom100",
                            Icon::ZoomIn,
                            "100%",
                            Act::ZoomTo(1.0),
                            true,
                            false,
                            "Zoom to 100%",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Show",
                    vec![
                        self.rbtn(
                            "show-filters",
                            Icon::Filter,
                            "Filters",
                            Act::ToggleFilters,
                            true,
                            self.show_filters,
                            "Show or hide the Filters pane",
                            cx,
                        ),
                        self.rbtn(
                            "show-fields",
                            Icon::DataView,
                            "Fields",
                            Act::ToggleFields,
                            true,
                            self.show_fields,
                            "Show or hide the Fields pane",
                            cx,
                        ),
                        self.rbtn(
                            "show-viz",
                            Icon::Chart(VisualKind::Column),
                            "Visualizations",
                            Act::ToggleViz,
                            true,
                            self.show_viz,
                            "Show or hide the Visualizations pane",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                let names: Vec<String> = {
                    let ws = self.ws.lock().unwrap();
                    ws.dashboard.bookmarks.iter().map(|b| b.name.clone()).collect()
                };
                let mut marks = vec![self.rbtn(
                    "add-bookmark",
                    Icon::Measure,
                    "Add bookmark",
                    Act::AddBookmark,
                    true,
                    false,
                    "Capture the page, filters, slicers and selection",
                    cx,
                )];
                let mut list: Vec<AnyElement> = Vec::new();
                for name in names.iter().rev().take(6) {
                    let n = name.clone();
                    list.push(
                        div()
                            .id(SharedString::from(format!("bm-{name}")))
                            .h(px(18.))
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded(px(2.))
                            .text_size(px(10.))
                            .text_color(rgb(TEXT))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.act(Act::ApplyBookmark(n.clone()), window, cx)
                            }))
                            .child(name.clone())
                            .into_any_element(),
                    );
                }
                if !list.is_empty() {
                    marks.push(
                        div()
                            .id("bookmark-list")
                            .h(px(62.))
                            .overflow_scroll()
                            .flex()
                            .flex_col()
                            .children(list)
                            .into_any_element(),
                    );
                }
                out.push(Self::group("Bookmarks", marks));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Window",
                    vec![
                        self.rbtn(
                            "reset-layout",
                            Icon::Grid,
                            "Reset layout",
                            Act::ResetLayout,
                            true,
                            false,
                            "Show all panes and fit the page",
                            cx,
                        ),
                        self.rbtn(
                            "auto-layout",
                            Icon::Grid,
                            "Auto layout",
                            Act::AutoLayout,
                            true,
                            false,
                            "Pack the visuals into a grid",
                            cx,
                        ),
                        self.rbtn(
                            "audit",
                            Icon::Sparkle,
                            "Audit page",
                            Act::Audit,
                            true,
                            false,
                            "Run the design audit",
                            cx,
                        ),
                    ],
                ));
            }
            RibbonTab::Help => {
                out.push(Self::group(
                    "About",
                    vec![self.rbtn(
                        "about",
                        Icon::Help,
                        "About",
                        Act::About,
                        true,
                        false,
                        "Version and build information",
                        cx,
                    )],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Learn",
                    vec![
                        self.rbtn(
                            "shortcuts",
                            Icon::Interactions,
                            "Shortcuts",
                            Act::Shortcuts,
                            true,
                            false,
                            "Show mouse and keyboard shortcuts",
                            cx,
                        ),
                        self.rbtn(
                            "docs",
                            Icon::Page,
                            "Docs",
                            Act::Docs,
                            true,
                            false,
                            "Open README.md",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Agent",
                    vec![self.rbtn(
                        "mcp-setup",
                        Icon::Sparkle,
                        "MCP setup",
                        Act::McpSetup,
                        true,
                        false,
                        "Show how to connect an MCP agent",
                        cx,
                    )],
                ));
            }
            RibbonTab::File => {
                out.push(Self::group(
                    "Report",
                    vec![
                        self.rbtn(
                            "file-open",
                            Icon::Open,
                            "Open",
                            Act::OpenProject,
                            true,
                            false,
                            "Open a GraphCraft project",
                            cx,
                        ),
                        self.rbtn(
                            "file-save",
                            Icon::Save,
                            "Save",
                            Act::SaveProject,
                            true,
                            false,
                            "Save the project",
                            cx,
                        ),
                        self.rbtn(
                            "file-saveas",
                            Icon::Save,
                            "Save as",
                            Act::SaveAs,
                            true,
                            false,
                            "Save the project under a new name",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Export",
                    vec![
                        self.rbtn(
                            "file-png",
                            Icon::Export,
                            "Export PNG",
                            Act::ExportPng,
                            true,
                            false,
                            "Export the page as a PNG",
                            cx,
                        ),
                        self.rbtn(
                            "file-svg",
                            Icon::Export,
                            "Export SVG",
                            Act::ExportSvg,
                            true,
                            false,
                            "Export the page as SVG",
                            cx,
                        ),
                        self.rbtn(
                            "file-publish",
                            Icon::Publish,
                            "Publish",
                            Act::Publish,
                            true,
                            false,
                            "Publish a PNG snapshot",
                            cx,
                        ),
                    ],
                ));
                out.push(group_rule().into_any_element());
                out.push(Self::group(
                    "Info",
                    vec![
                        self.rbtn(
                            "file-about",
                            Icon::Help,
                            "About",
                            Act::About,
                            true,
                            false,
                            "About GraphCraft",
                            cx,
                        ),
                        self.rbtn(
                            "file-exit",
                            Icon::Close,
                            "Exit",
                            Act::Exit,
                            true,
                            false,
                            "Close GraphCraft",
                            cx,
                        ),
                    ],
                ));
            }
        }
        out
    }

    fn title_strip(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (name, rev) = {
            let ws = self.ws.lock().unwrap();
            (ws.name.clone(), ws.revision)
        };
        let focus = self.search_focus.is_focused(window);
        div()
            .h(px(TITLE_H))
            .w_full()
            .flex()
            .items_center()
            .px_3()
            .gap_3()
            .bg(rgb(RIBBON))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .size(px(18.))
                            .rounded(px(3.))
                            .bg(rgb(ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child("G"),
                    )
                    .child(
                        div()
                            .id("quick-undo")
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.act(Act::Undo, window, cx)),
                            )
                            .child(icons::icon(Icon::Undo, 14.0, icons::CHARCOAL)),
                    )
                    .child(
                        div()
                            .id("quick-redo")
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.act(Act::Redo, window, cx)),
                            )
                            .child(icons::icon(Icon::Redo, 14.0, icons::CHARCOAL)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(TEXT))
                            .child(format!("{name} - GraphCraft")),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(FAINT))
                            .child(format!("rev {rev}")),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .w(px(360.))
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .h(px(22.))
                            .rounded(px(2.))
                            .bg(rgb(CARD))
                            .border_1()
                            .border_color(rgb(if focus { BLUE } else { BORDER }))
                            .child(icons::icon(Icon::Search, 13.0, icons::MUTED))
                            .child(text_field(&self.search, "Search", focus, 20.0)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child("GraphCraft"),
                    )
                    .child(
                        div()
                            .size(px(20.))
                            .rounded(px(10.))
                            .bg(rgb(0x8A8886))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(9.))
                            .text_color(rgb(CARD))
                            .child("GC"),
                    ),
            )
            .into_any_element()
    }

    fn rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut items: Vec<AnyElement> = Vec::new();
        for (view, icon, label) in [
            (MainView::Report, Icon::Report, "Report view"),
            (MainView::Data, Icon::DataView, "Data view"),
            (MainView::Model, Icon::ModelView, "Model view"),
        ] {
            let active = self.view == view;
            items.push(
                div()
                    .id(SharedString::from(format!("rail-{label}")))
                    .h(px(42.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .relative()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .when(active, |d| d.bg(rgb(CARD)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.act(Act::View(view), window, cx);
                    }))
                    .child(icons::icon(
                        icon,
                        18.0,
                        if active {
                            icons::CHARCOAL
                        } else {
                            icons::MUTED
                        },
                    ))
                    .when(active, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(6.))
                                .w(px(3.))
                                .h(px(30.))
                                .bg(rgb(ACCENT)),
                        )
                    })
                    .into_any_element(),
            );
        }
        div()
            .w(px(RAIL_W))
            .h_full()
            .flex()
            .flex_col()
            .pt(px(6.))
            .gap(px(2.))
            .bg(rgb(RIBBON))
            .border_r_1()
            .border_color(rgb(BORDER))
            .children(items)
            .into_any_element()
    }

    // ---------------------------------------------------------------------
    // Report view
    // ---------------------------------------------------------------------

    fn report_view(
        &mut self,
        frame: Frame,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (cw, ch, theme_name) = {
            let ws = self.ws.lock().unwrap();
            (
                ws.dashboard.canvas_width,
                ws.dashboard.canvas_height,
                ws.dashboard.theme.clone(),
            )
        };
        let fit = ((frame.center_w - 40.0) / cw)
            .min((frame.center_h - 40.0) / ch)
            .clamp(0.25, 1.6);
        self.last_fit = fit;
        let scale = self.zoom.unwrap_or(fit).clamp(0.2, 2.0);
        let origin = point(
            px(frame.center_x + (frame.center_w - cw * scale) / 2.0),
            px(frame.center_y + (frame.center_h - ch * scale) / 2.0),
        );
        let view = View::new(origin, scale);
        let scene = self.ensure_scene(cw, ch);
        let (sel_rect, selection_label, visual_count) = {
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
            (sel_rect, selection_label, ws.dashboard.visuals.len())
        };
        let accent = rgb(BLUE);
        let scene_for_paint = scene;
        let view_for_paint = view;

        let mut overlay: Vec<AnyElement> = Vec::new();
        if let Some(r) = sel_rect {
            overlay.push(
                div()
                    .absolute()
                    .left(view.p(r.x, r.y).x - px(frame.center_x))
                    .top(view.p(r.x, r.y).y - px(frame.center_y))
                    .w(px(r.w * scale))
                    .h(px(r.h * scale))
                    .border_2()
                    .border_color(accent)
                    .rounded(px(2.))
                    .into_any_element(),
            );
            for (x, y) in [
                (r.x, r.y),
                (r.x + r.w, r.y),
                (r.x, r.y + r.h),
                (r.x + r.w, r.y + r.h),
            ] {
                overlay.push(
                    div()
                        .absolute()
                        .left(view.p(x, y).x - px(frame.center_x) - px(3.))
                        .top(view.p(x, y).y - px(frame.center_y) - px(3.))
                        .size(px(6.))
                        .bg(accent)
                        .into_any_element(),
                );
            }
        }
        if let Some(text) = &selection_label {
            overlay.push(
                div()
                    .absolute()
                    .left(px(12.))
                    .top(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(24.))
                            .pl(px(8.))
                            .pr(px(4.))
                            .rounded(px(2.))
                            .bg(rgb(CARD))
                            .border_1()
                            .border_color(rgb(BORDER_STRONG))
                            .child(pill(format!("cross-filter · {text}"), BLUE, 0xEFF6FF))
                            .child(
                                ghost_button("clear-selection", "Clear").on_click(cx.listener(
                                    |this, _, window, cx| this.act(Act::ClearSelection, window, cx),
                                )),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if visual_count == 0 {
            overlay.push(
                div()
                    .absolute()
                    .left(px(frame.center_w / 2.0 - 130.0))
                    .top(px(frame.center_h / 2.0 - 20.0))
                    .w(px(260.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "Page {} is empty. Use Insert ▸ New visual, or pick a chart in Visualizations.",
                        {
                            let ws = self.ws.lock().unwrap();
                            ws.dashboard.active + 1
                        }
                    ))
                    .into_any_element(),
            );
        }

        div()
            .relative()
            .w_full()
            .h_full()
            .bg(rgb(CANVAS))
            .child(
                div()
                    .absolute()
                    .left(view.origin.x - px(frame.center_x))
                    .top(view.origin.y - px(frame.center_y))
                    .w(px(cw * scale))
                    .h(px(ch * scale))
                    .bg(rgb(CARD))
                    .border_1()
                    .border_color(rgb(BORDER_STRONG)),
            )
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
            .child(
                div()
                    .absolute()
                    .right(px(8.))
                    .bottom(px(6.))
                    .text_size(px(9.5))
                    .text_color(rgb(FAINT))
                    .child(format!("{theme_name} · {}%", (scale * 100.0).round())),
            )
            .into_any_element()
    }

    fn data_view(&mut self, frame: Frame, cx: &mut Context<Self>) -> AnyElement {
        let (tables, active, rows, cols, selected_table, steps, calc, total_rows) = {
            let ws = self.ws.lock().unwrap();
            let ds = ws.ds();
            let names: Vec<(String, usize)> = ds
                .tables
                .iter()
                .map(|t| (t.name.clone(), t.rows.len()))
                .collect();
            let idx = self.data_table.min(ds.tables.len().saturating_sub(1));
            let table = ds.tables.get(idx);
            let cols: Vec<(String, bool)> = table
                .map(|t| {
                    t.columns
                        .iter()
                        .map(|c| (c.name.clone(), c.data_type.is_numeric()))
                        .collect()
                })
                .unwrap_or_default();
            let steps: Vec<(String, String)> = table
                .map(|t| t.steps.iter().map(|s| (s.describe(), s.m_function().to_string())).collect())
                .unwrap_or_default();
            let calc: Vec<(String, String)> = table
                .map(|t| {
                    t.columns
                        .iter()
                        .filter_map(|c| c.expression.as_ref().map(|e| (c.name.clone(), e.clone())))
                        .collect()
                })
                .unwrap_or_default();
            let total_rows = table.map(|t| t.rows.len()).unwrap_or(0);
            let rows: Vec<Vec<String>> = table
                .map(|t| {
                    t.rows
                        .iter()
                        .take(200)
                        .map(|r| r.iter().map(|v| v.as_text()).collect())
                        .collect()
                })
                .unwrap_or_default();
            (
                names,
                idx,
                rows,
                cols,
                table.map(|t| t.name.clone()).unwrap_or_default(),
                steps,
                calc,
                total_rows,
            )
        };
        let sel_col = self
            .data_column
            .clone()
            .filter(|c| cols.iter().any(|(n, _)| n == c));
        let mut widths: Vec<f32> = cols
            .iter()
            .map(|(name, _)| graphcraft_core::scale::text_width(name, 11.0).max(80.0) + 20.0)
            .collect();
        for row in rows.iter().take(60) {
            for (i, cell) in row.iter().enumerate() {
                if i < widths.len() {
                    widths[i] = widths[i]
                        .max(graphcraft_core::scale::text_width(cell, 11.0) + 20.0)
                        .min(260.0);
                }
            }
        }
        let total_w: f32 = widths.iter().sum();

        let mut table_chips: Vec<AnyElement> = Vec::new();
        for (i, (name, count)) in tables.iter().enumerate() {
            let act = i != active;
            table_chips.push(
                div()
                    .id(SharedString::from(format!("dtable-{name}")))
                    .h(px(26.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(2.))
                    .cursor_pointer()
                    .bg(rgb(if act { CARD } else { ACTIVE }))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .text_size(px(11.))
                    .text_color(rgb(TEXT))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.data_table = i;
                        this.data_column = None;
                        cx.notify();
                    }))
                    .child(icons::icon(Icon::DataView, 12.0, icons::MUTED))
                    .child(name.clone())
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(FAINT))
                            .child(format!("{count}")),
                    )
                    .into_any_element(),
            );
        }

        let mut header: Vec<AnyElement> = Vec::new();
        for (i, (name, numeric)) in cols.iter().enumerate() {
            let is_sel = sel_col.as_deref() == Some(name.as_str());
            let is_calc = calc.iter().any(|(c, _)| c == name);
            let n = name.clone();
            header.push(
                div()
                    .id(SharedString::from(format!("dhead-{name}")))
                    .w(px(widths[i]))
                    .h_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(10.5))
                    .text_color(rgb(if is_sel { BLUE } else { MUTED }))
                    .when(is_sel, |d| d.bg(rgb(0xEFF6FF)).font_weight(FontWeight::SEMIBOLD))
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.data_column = if this.data_column.as_deref() == Some(n.as_str()) { None } else { Some(n.clone()) };
                        cx.notify();
                    }))
                    .child(name.clone())
                    .child(
                        div()
                            .text_size(px(8.5))
                            .text_color(rgb(if is_calc { BLUE } else { FAINT }))
                            .child(if is_calc { "ƒx" } else if *numeric { "123" } else { "abc" }),
                    )
                    .into_any_element(),
            );
        }

        // Power Query toolbar: one-click applied steps on the selected column.
        let mut tools_row: Vec<AnyElement> = Vec::new();
        let step_btn = |id: String, text: &'static str, enabled: bool, step: serde_json::Value, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(id))
                .h(px(24.))
                .px_2()
                .flex()
                .items_center()
                .rounded(px(2.))
                .border_1()
                .border_color(rgb(BORDER))
                .text_size(px(10.5))
                .text_color(rgb(if enabled { TEXT } else { FAINT }))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .on_click(cx.listener(move |this, _, window, cx| this.act(Act::Step(step.clone()), window, cx)))
                })
                .child(text)
                .into_any_element()
        };
        let c = sel_col.clone().unwrap_or_default();
        let on = sel_col.is_some();
        let numeric_sel = cols.iter().any(|(n, num)| *n == c && *num);
        for (text, step) in [
            ("Remove column", json!({"op":"remove_columns","columns":[c]})),
            ("Keep only", json!({"op":"keep_columns","columns":[c]})),
            ("Sort ↑", json!({"op":"sort_rows","column":c})),
            ("Sort ↓", json!({"op":"sort_rows","column":c,"descending":true})),
            ("Remove blanks", json!({"op":"filter_rows","column":c,"condition":"not_null"})),
            ("Remove duplicates", json!({"op":"remove_duplicates","columns":[c]})),
            ("Fill down", json!({"op":"fill_down","column":c})),
            ("UPPERCASE", json!({"op":"text_transform","column":c,"transform":"upper"})),
            ("Trim", json!({"op":"text_transform","column":c,"transform":"trim"})),
            (if numeric_sel { "To text" } else { "To number" }, json!({"op":"change_type","column":c,"to": if numeric_sel { "text" } else { "decimal" }})),
        ] {
            tools_row.push(step_btn(format!("pq-{text}"), text, on, step, cx));
        }
        tools_row.push(step_btn("pq-index".into(), "Add index", true, json!({"op":"add_index","name":"Index","start":1}), cx));
        tools_row.push(step_btn("pq-dedupe".into(), "Remove duplicate rows", true, json!({"op":"remove_duplicates"}), cx));

        let mut step_rows: Vec<AnyElement> = vec![div()
            .h(px(24.))
            .px_2()
            .flex()
            .items_center()
            .text_size(px(10.5))
            .text_color(rgb(MUTED))
            .child("Source")
            .into_any_element()];
        for (i, (desc, m)) in steps.iter().enumerate() {
            step_rows.push(
                div()
                    .min_h(px(28.))
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .rounded(px(2.))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT)).child(desc.clone()))
                            .child(div().text_size(px(9.)).text_color(rgb(FAINT)).child(m.clone())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("rmstep-{i}")))
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(2.))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(0xFDE7E9)))
                            .on_click(cx.listener(move |this, _, window, cx| this.act(Act::RemoveStep(i), window, cx)))
                            .child(icons::icon(Icon::Close, 9.0, icons::MUTED)),
                    )
                    .into_any_element(),
            );
        }
        for (name, expr) in &calc {
            step_rows.push(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_col()
                    .child(div().text_size(px(10.5)).text_color(rgb(BLUE)).child(format!("ƒx {name}")))
                    .child(div().text_size(px(9.)).text_color(rgb(FAINT)).child(expr.clone()))
                    .into_any_element(),
            );
        }
        let mut body: Vec<AnyElement> = Vec::new();
        for (r, row) in rows.iter().enumerate() {
            let mut cells: Vec<AnyElement> = Vec::new();
            for (i, cell) in row.iter().enumerate() {
                let numeric = cols.get(i).map(|c| c.1).unwrap_or(false);
                cells.push(
                    div()
                        .w(px(widths[i]))
                        .px_2()
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(rgb(TEXT))
                        .border_r_1()
                        .border_color(rgb(0xEFEDEB))
                        .when(numeric, |d| d.justify_end())
                        .child(cell.clone())
                        .into_any_element(),
                );
            }
            body.push(
                div()
                    .h(px(24.))
                    .flex()
                    .when(r % 2 == 1, |d| d.bg(rgb(0xFAF9F8)))
                    .children(cells)
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .bg(rgb(CARD))
            .child(
                div()
                    .h(px(38.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(format!(
                                "{selected_table} · {total_rows} rows{}",
                                if total_rows > rows.len() { format!(" (showing {})", rows.len()) } else { String::new() }
                            )),
                    )
                    .child(div().w(px(12.)))
                    .children(table_chips),
            )
            .child(
                div()
                    .min_h(px(36.))
                    .px_3()
                    .py_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(0xFAF9F8))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(MUTED))
                            .mr_1()
                            .child(match &sel_col {
                                Some(c) => format!("Transform {c}:"),
                                None => "Power Query · select a column header:".to_string(),
                            }),
                    )
                    .children(tools_row),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h(px(0.))
                    .child(
                        div().id("data-grid").flex_1().overflow_scroll().child(
                            div()
                                .w(px(total_w.max(frame.center_w - 250.0)))
                                .child(
                                    div()
                                        .h(px(28.))
                                        .flex()
                                        .bg(rgb(0xF7F6F5))
                                        .border_b_1()
                                        .border_color(rgb(BORDER))
                                        .children(header),
                                )
                                .children(body),
                        ),
                    )
                    .child(
                        div()
                            .id("applied-steps")
                            .w(px(250.))
                            .h_full()
                            .overflow_scroll()
                            .border_l_1()
                            .border_color(rgb(BORDER))
                            .p_2()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT))
                                    .pb_1()
                                    .child("Applied steps"),
                            )
                            .children(step_rows),
                    ),
            )
            .into_any_element()
    }

    fn model_view(&mut self, frame: Frame, cx: &mut Context<Self>) -> AnyElement {
        let rel_info: Vec<(String, String, bool, bool)> = {
            let ws = self.ws.lock().unwrap();
            let ds = ws.ds();
            let idx = ds.index();
            ds.relationships
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let card = idx
                        .rel_for_source(i)
                        .map(|x| x.cardinality.label().to_string())
                        .unwrap_or_else(|| if r.active { "*:* (unused)".into() } else { "inactive".into() });
                    (
                        format!("{}[{}] → {}[{}]", r.from_table, r.from_column, r.to_table, r.to_column),
                        card,
                        r.cross_filter == graphcraft_core::dataset::CrossFilter::Both,
                        r.active,
                    )
                })
                .collect()
        };
        let mut rel_rows: Vec<AnyElement> = Vec::new();
        for (i, (desc, card, both, active)) in rel_info.iter().enumerate() {
            let toggle = |id: String, text: String, on: bool, act: Act, cx: &mut Context<Self>| {
                div()
                    .id(SharedString::from(id))
                    .h(px(18.))
                    .px_1()
                    .flex()
                    .items_center()
                    .rounded(px(2.))
                    .border_1()
                    .border_color(rgb(if on { BLUE } else { BORDER }))
                    .bg(rgb(if on { 0xEFF6FF } else { CARD }))
                    .text_size(px(9.5))
                    .text_color(rgb(TEXT))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, window, cx| this.act(act.clone(), window, cx)))
                    .child(text)
                    .into_any_element()
            };
            rel_rows.push(
                div()
                    .py_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(if *active { TEXT } else { FAINT }))
                            .child(desc.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().text_size(px(9.5)).text_color(rgb(MUTED)).w(px(64.)).child(card.clone()))
                            .child(toggle(
                                format!("rel-dir-{i}"),
                                if *both { "↔ Both".into() } else { "→ Single".into() },
                                *both,
                                Act::SetRelationship(i, json!({ "cross_filter": if *both { "single" } else { "both" } })),
                                cx,
                            ))
                            .child(toggle(
                                format!("rel-act-{i}"),
                                if *active { "Active".into() } else { "Inactive".into() },
                                *active,
                                Act::SetRelationship(i, json!({ "active": !*active })),
                                cx,
                            ))
                            .child(toggle(format!("rel-del-{i}"), "Delete".into(), false, Act::DeleteRelationship(i), cx)),
                    )
                    .into_any_element(),
            );
        }
        let (tables, relationships) = {
            let ws = self.ws.lock().unwrap();
            let ds = ws.ds();
            let tables: Vec<(String, Vec<(String, bool)>, usize)> = ds
                .tables
                .iter()
                .map(|t| {
                    (
                        t.name.clone(),
                        t.columns
                            .iter()
                            .map(|c| {
                                let key = t.columns.iter().any(|_| false);
                                let _ = key;
                                (c.name.clone(), c.data_type.is_numeric())
                            })
                            .collect(),
                        t.rows.len(),
                    )
                })
                .collect();
            let rels: Vec<(String, String, String, String)> = ds
                .relationships
                .iter()
                .map(|r| {
                    (
                        r.from_table.clone(),
                        r.from_column.clone(),
                        r.to_table.clone(),
                        r.to_column.clone(),
                    )
                })
                .collect();
            (tables, rels)
        };

        let card_w = 236.0f32;
        let card_h = 172.0f32;
        let cols = ((frame.center_w - 40.0) / (card_w + 28.0)).floor().max(1.0) as usize;
        let mut positions: Vec<(String, f32, f32)> = Vec::new();
        for (i, (name, _, _)) in tables.iter().enumerate() {
            let x = 24.0 + (i % cols) as f32 * (card_w + 28.0);
            let y = 24.0 + (i / cols) as f32 * (card_h + 36.0);
            positions.push((name.clone(), x, y));
        }

        let rels_for_lines = relationships.clone();
        let pos_for_lines = positions.clone();
        let origin = point(px(frame.center_x), px(frame.center_y));
        let mut cards: Vec<AnyElement> = Vec::new();
        for (i, (name, columns, rows)) in tables.iter().enumerate() {
            let (_, x, y) = &positions[i];
            let mut col_rows: Vec<AnyElement> = Vec::new();
            for (c, numeric) in columns.iter().take(9) {
                let is_key = relationships
                    .iter()
                    .any(|(ft, fc, tt, tc)| (ft == name && fc == c) || (tt == name && tc == c));
                col_rows.push(
                    div()
                        .h(px(20.))
                        .px_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(10.5))
                        .text_color(rgb(TEXT))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .when(is_key, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .child(c.clone())
                                .when(is_key, |d| {
                                    d.child(div().size(px(5.)).rounded(px(3.)).bg(rgb(ACCENT)))
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(8.5))
                                .text_color(rgb(FAINT))
                                .child(if *numeric { "123" } else { "abc" }),
                        )
                        .into_any_element(),
                );
            }
            cards.push(
                div()
                    .absolute()
                    .left(px(*x))
                    .top(px(*y))
                    .w(px(card_w))
                    .h(px(card_h))
                    .bg(rgb(CARD))
                    .border_1()
                    .border_color(rgb(BORDER_STRONG))
                    .rounded(px(2.))
                    .overflow_hidden()
                    .child(
                        div()
                            .h(px(26.))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .bg(rgb(0xF7F6F5))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icons::icon(
                                        Icon::Chart(VisualKind::Table),
                                        12.0,
                                        icons::BLUE,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT))
                                            .child(name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .text_color(rgb(FAINT))
                                    .child(format!("{rows}")),
                            ),
                    )
                    .child(div().flex().flex_col().children(col_rows))
                    .into_any_element(),
            );
        }

        div()
            .relative()
            .w_full()
            .h_full()
            .bg(rgb(0xF7F6F5))
            .child(gpui::canvas(
                move |_, _, _| {},
                move |_, _, window, _| {
                    for (ft, _, tt, _) in &rels_for_lines {
                        let a = pos_for_lines.iter().find(|(n, _, _)| n == ft);
                        let b = pos_for_lines.iter().find(|(n, _, _)| n == tt);
                        if let (Some((_, ax, ay)), Some((_, bx, by))) = (a, b) {
                            let start =
                                point(origin.x + px(*ax + card_w), origin.y + px(*ay + 60.0));
                            let end = point(origin.x + px(*bx), origin.y + px(*by + 60.0));
                            let mid_x =
                                point(px((f32::from(start.x) + f32::from(end.x)) / 2.0), start.y);
                            let mut builder = PathBuilder::stroke(px(1.6));
                            builder.move_to(start);
                            builder.line_to(mid_x);
                            builder.line_to(point(mid_x.x, end.y));
                            builder.line_to(end);
                            if let Ok(path) = builder.build() {
                                window.paint_path(path, rgb(0xB3B0AD));
                            }
                            for p in [start, end] {
                                window.paint_quad(gpui::quad(
                                    gpui::Bounds::new(
                                        p - point(px(3.), px(3.)),
                                        size(px(6.), px(6.)),
                                    ),
                                    px(3.),
                                    rgb(ACCENT),
                                    px(0.),
                                    gpui::transparent_black(),
                                    Default::default(),
                                ));
                            }
                        }
                    }
                },
            ))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h_full()
                    .children(cards),
            )
            .child(
                div()
                    .absolute()
                    .left(px(24.))
                    .bottom(px(12.))
                    .text_size(px(10.))
                    .text_color(rgb(FAINT))
                    .child(format!(
                        "{} tables · {} relationships · click a field in Fields to build",
                        tables.len(),
                        relationships.len()
                    )),
            )
            .child(
                div()
                    .id("rel-manager")
                    .absolute()
                    .right(px(16.))
                    .bottom(px(16.))
                    .w(px(330.))
                    .max_h(px(320.))
                    .overflow_scroll()
                    .bg(rgb(CARD))
                    .border_1()
                    .border_color(rgb(BORDER_STRONG))
                    .rounded(px(2.))
                    .p_2()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .pb_1()
                            .child("Manage relationships"),
                    )
                    .children(rel_rows),
            )
            .into_any_element()
    }

    // ---------------------------------------------------------------------
    // Panes
    // ---------------------------------------------------------------------

    fn filters_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (page_filters, visual_filters, selection, visual) = {
            let ws = self.ws.lock().unwrap();
            let visual = self
                .selected
                .as_ref()
                .and_then(|id| ws.dashboard.get(id))
                .cloned();
            (
                ws.dashboard.filters.clone(),
                visual
                    .as_ref()
                    .map(|v| v.filters.clone())
                    .unwrap_or_default(),
                ws.dashboard.selection.clone(),
                visual,
            )
        };
        let mut page_cards: Vec<AnyElement> = Vec::new();
        if let Some(sel) = &selection {
            page_cards.push(self.filter_card(
                format!("{} (selection)", sel.column),
                format!("is {}", sel.values.join(", ")),
                None,
                cx,
            ));
        }

        // Page level filter cards, one per categorical field on the page,
        // matching Power BI's "(All)" cards. Expanding one shows values.
        let page_fields: Vec<FieldRef> = {
            let ws = self.ws.lock().unwrap();
            let mut out: Vec<FieldRef> = Vec::new();
            for v in &ws.dashboard.visuals {
                for b in v.bindings_of(Role::Category) {
                    if let Bound::Field { field } = &b.bound {
                        if !out.iter().any(|f| f.query_ref() == field.query_ref()) {
                            out.push(field.clone());
                        }
                    }
                }
            }
            out.truncate(5);
            out
        };
        for field in page_fields {
            let selected_values: Vec<String> = page_filters
                .iter()
                .find_map(|f| match f {
                    graphcraft_core::query::Filter::In { field: ff, values } if ff == &field => {
                        Some(values.iter().map(|x| x.as_text()).collect())
                    }
                    _ => None,
                })
                .unwrap_or_default();
            let distinct = {
                let ws = self.ws.lock().unwrap();
                ws.ds()
                    .table(&field.table)
                    .map(|t| t.distinct_values(&field.column, 8))
                    .unwrap_or_default()
            };
            let open = self
                .filter_open
                .as_ref()
                .map(|f| f.query_ref() == field.query_ref())
                .unwrap_or(false);
            let summary = if selected_values.is_empty() {
                "is (All)".to_string()
            } else {
                format!(
                    "is {}",
                    summarize_values(
                        &selected_values
                            .iter()
                            .map(|s| graphcraft_core::value::Value::Text(s.clone()))
                            .collect::<Vec<_>>()
                    )
                )
            };
            let mut card_children: Vec<AnyElement> = Vec::new();
            let f2 = field.clone();
            card_children.push(
                div()
                    .id(SharedString::from(format!("pf-head-{}", field.query_ref())))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let same = this
                            .filter_open
                            .as_ref()
                            .map(|f| f.query_ref() == f2.query_ref())
                            .unwrap_or(false);
                        this.filter_open = if same { None } else { Some(f2.clone()) };
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(field.column.clone()),
                    )
                    .child(icons::icon(
                        if open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        },
                        10.0,
                        icons::MUTED,
                    ))
                    .into_any_element(),
            );
            card_children.push(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(if selected_values.is_empty() {
                        MUTED
                    } else {
                        BLUE
                    }))
                    .child(summary)
                    .into_any_element(),
            );
            if open {
                card_children.push(divider().into_any_element());
                for value in distinct {
                    let checked = selected_values.iter().any(|s| s == &value);
                    let id = field.clone();
                    let value2 = value.clone();
                    card_children.push(
                        div()
                            .id(SharedString::from(format!(
                                "pf-{}-{value}",
                                field.query_ref()
                            )))
                            .h(px(22.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next: Vec<String> = {
                                    let ws = this.ws.lock().unwrap();
                                    ws.dashboard
                                        .filters
                                        .iter()
                                        .find_map(|f| match f {
                                            graphcraft_core::query::Filter::In {
                                                field: ff,
                                                values,
                                            } if ff == &id => {
                                                Some(values.iter().map(|x| x.as_text()).collect())
                                            }
                                            _ => None,
                                        })
                                        .unwrap_or_default()
                                };
                                if next.iter().any(|s| s == &value2) {
                                    next.retain(|s| s != &value2);
                                } else {
                                    next.push(value2.clone());
                                }
                                let _ = this.run(
                                    "graphcraft_set_page_filter",
                                    json!({
                                        "field": id.query_ref(),
                                        "values": next
                                    }),
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .size(px(12.))
                                    .rounded(px(2.))
                                    .border_1()
                                    .border_color(rgb(if checked { BLUE } else { BORDER_STRONG }))
                                    .bg(rgb(if checked { BLUE } else { CARD }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(8.))
                                    .text_color(rgb(CARD))
                                    .child(if checked { "✓" } else { "" }),
                            )
                            .child(div().text_size(px(10.5)).text_color(rgb(TEXT)).child(value))
                            .into_any_element(),
                    );
                }
            }
            page_cards.push(
                div()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .bg(rgb(CARD))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded(px(2.))
                    .children(card_children)
                    .into_any_element(),
            );
        }
        if page_cards.is_empty() {
            page_cards.push(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(10.5))
                    .text_color(rgb(FAINT))
                    .child("No categorical fields on this page yet.")
                    .into_any_element(),
            );
        }

        let mut visual_cards: Vec<AnyElement> = Vec::new();
        for f in &visual_filters {
            if let graphcraft_core::query::Filter::In { field, values } = f {
                visual_cards.push(self.filter_card(
                    field.column.clone(),
                    format!("is {}", summarize_values(values)),
                    Some(field.column.clone()),
                    cx,
                ));
            }
        }
        if visual_cards.is_empty() {
            visual_cards.push(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(10.5))
                    .text_color(rgb(FAINT))
                    .child(if visual.is_some() {
                        "No filters on this visual yet."
                    } else {
                        "Select a visual to filter it."
                    })
                    .into_any_element(),
            );
        }

        // Value checklist for the selected visual's first category field.
        let mut value_list: Vec<AnyElement> = Vec::new();
        if let Some(v) = &visual {
            let first_cat = v.bindings_of(Role::Category).find_map(|b| match &b.bound {
                Bound::Field { field } => Some(field.clone()),
                _ => None,
            });
            if let Some(field) = first_cat {
                let (distinct, selected) = {
                    let ws = self.ws.lock().unwrap();
                    let ds = ws.ds();
                    let distinct = ds
                        .table(&field.table)
                        .map(|t| t.distinct_values(&field.column, 10))
                        .unwrap_or_default();
                    let selected: Vec<String> = v
                        .filters
                        .iter()
                        .find_map(|f| match f {
                            graphcraft_core::query::Filter::In { field: ff, values }
                                if ff == &field =>
                            {
                                Some(values.iter().map(|x| x.as_text()).collect())
                            }
                            _ => None,
                        })
                        .unwrap_or_default();
                    (distinct, selected)
                };
                if !distinct.is_empty() {
                    value_list.push(
                        div()
                            .px_2()
                            .pt_2()
                            .text_size(px(10.))
                            .text_color(rgb(MUTED))
                            .child(field.column.clone())
                            .into_any_element(),
                    );
                    for value in distinct {
                        let checked = selected.iter().any(|s| s == &value);
                        let id = v.id.clone();
                        let field2 = field.clone();
                        let value2 = value.clone();
                        value_list.push(
                            div()
                                .id(SharedString::from(format!("fv-{value}-{id}")))
                                .h(px(22.))
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .hover(|d| d.bg(rgb(HOVER)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next: Vec<String> = {
                                        let ws = this.ws.lock().unwrap();
                                        ws.dashboard
                                            .get(&id)
                                            .map(|v| {
                                                v.filters
                                                    .iter()
                                                    .find_map(|f| match f {
                                                        graphcraft_core::query::Filter::In {
                                                            field: ff,
                                                            values,
                                                        } if ff.column == field2.column
                                                            && ff.table == field2.table =>
                                                        {
                                                            Some(
                                                                values
                                                                    .iter()
                                                                    .map(|x| x.as_text())
                                                                    .collect(),
                                                            )
                                                        }
                                                        _ => None,
                                                    })
                                                    .unwrap_or_default()
                                            })
                                            .unwrap_or_default()
                                    };
                                    if next.iter().any(|s| s == &value2) {
                                        next.retain(|s| s != &value2);
                                    } else {
                                        next.push(value2.clone());
                                    }
                                    let _ = this.run(
                                        "graphcraft_set_visual_filter",
                                        json!({
                                            "visual_id": id,
                                            "field": field2.query_ref(),
                                            "values": next
                                        }),
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .size(px(12.))
                                        .rounded(px(2.))
                                        .border_1()
                                        .border_color(rgb(if checked {
                                            BLUE
                                        } else {
                                            BORDER_STRONG
                                        }))
                                        .bg(rgb(if checked { BLUE } else { CARD }))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(8.))
                                        .text_color(rgb(CARD))
                                        .child(if checked { "✓" } else { "" }),
                                )
                                .child(div().text_size(px(10.5)).text_color(rgb(TEXT)).child(value))
                                .into_any_element(),
                        );
                    }
                }
            }
        }

        div()
            .w(px(FILTERS_W))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PANE))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(pane_header("Filters", Icon::Filter).child(
                pane_btn("hide-filters", Icon::Eye, false).on_click(
                    cx.listener(|this, _, window, cx| this.act(Act::ToggleFilters, window, cx)),
                ),
            ))
            .child(divider())
            .child(
                div()
                    .id("filters-body")
                    .flex_1()
                    .overflow_scroll()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(MUTED))
                            .child("FILTERS ON THIS PAGE"),
                    )
                    .children(page_cards)
                    .child(
                        div()
                            .pt_2()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(MUTED))
                            .child("FILTERS ON THIS VISUAL"),
                    )
                    .children(visual_cards)
                    .children(value_list),
            )
            .into_any_element()
    }

    fn filter_card(
        &self,
        title: String,
        summary: String,
        _field: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .bg(rgb(CARD))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(title),
                    )
                    .child(
                        div()
                            .id("clear-filter-card")
                            .size(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(2.))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.run("graphcraft_clear_selection", json!({}), cx);
                            }))
                            .child(icons::icon(Icon::Close, 9.0, icons::MUTED)),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(MUTED))
                    .child(summary),
            )
            .into_any_element()
    }

    fn viz_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let visual = self.selected_visual();
        let active_kind = visual.as_ref().map(|v| v.kind);
        let mut gallery: Vec<AnyElement> = Vec::new();
        for kind in VisualKind::ALL {
            let label = kind.label();
            let active = active_kind == Some(kind);
            let act = if visual.is_some() {
                Act::SetKind(kind)
            } else {
                Act::AddKind(kind)
            };
            let hint = if visual.is_some() {
                format!("Change this visual to {label}")
            } else {
                format!("Add a {label} visual")
            };
            let hint2 = hint.clone();
            gallery.push(
                div()
                    .id(SharedString::from(format!("gallery-{}", kind.slug())))
                    .size(px(42.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(2.))
                    .border_1()
                    .border_color(rgb(if active { BLUE } else { BORDER }))
                    .bg(rgb(if active { 0xEFF6FF } else { CARD }))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.act(act.clone(), window, cx)),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.hint = hint2.clone();
                        } else if this.hint == hint2 {
                            this.hint.clear();
                        }
                        cx.notify();
                    }))
                    .child(icons::icon(Icon::Chart(kind), 24.0, icons::CHARCOAL))
                    .into_any_element(),
            );
        }

        let mut wells: Vec<AnyElement> = Vec::new();
        if let Some(v) = &visual {
            for role in [Role::Category, Role::Series, Role::Values, Role::Tooltip] {
                let items: Vec<&graphcraft_core::visual::Binding> = v.bindings_of(role).collect();
                if role == Role::Series && !v.kind.supports_series() {
                    continue;
                }
                let active = self.active_role == role;
                let mut chips: Vec<AnyElement> = Vec::new();
                for b in &items {
                    let spec = b.bound.query_ref();
                    let keep: Vec<String> = items
                        .iter()
                        .filter(|x| x.bound.query_ref() != spec)
                        .map(|x| x.bound.query_ref())
                        .collect();
                    let id = v.id.clone();
                    let role_name = role.label().to_lowercase();
                    let spec2 = spec.clone();
                    chips.push(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .h(px(20.))
                            .pl_2()
                            .pr_1()
                            .rounded(px(2.))
                            .bg(rgb(0xEFF6FF))
                            .border_1()
                            .border_color(rgb(0xBFDDFB))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(TEXT))
                                    .child(b.bound.display()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("rm-{spec2}")))
                                    .size(px(14.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(2.))
                                    .cursor_pointer()
                                    .text_size(px(10.))
                                    .text_color(rgb(MUTED))
                                    .hover(|d| d.bg(rgb(0xFDE7E9)).text_color(rgb(RED)))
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
                let role_for_click = role;
                wells.push(
                    div()
                        .id(SharedString::from(format!("well-{}", role.label())))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_role = role_for_click;
                            this.status = format!(
                                "{} well active: click a field to add it",
                                role_for_click.label()
                            );
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(9.5))
                                        .text_color(rgb(if active { BLUE } else { MUTED }))
                                        .child(role.label()),
                                )
                                .when(active, |d| {
                                    d.child(
                                        div()
                                            .text_size(px(8.5))
                                            .text_color(rgb(BLUE))
                                            .child("active"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .min_h(px(26.))
                                .p_1()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .rounded(px(2.))
                                .border_1()
                                .border_color(rgb(if active { BLUE } else { BORDER_STRONG }))
                                .bg(rgb(0xFCFBFA))
                                .when(chips.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgb(FAINT))
                                            .child("Add data fields here"),
                                    )
                                })
                                .children(chips),
                        )
                        .into_any_element(),
                );
            }
            // Sort / labels / legend shortcuts, like the format card in Power BI.
            let mut quick: Vec<AnyElement> = Vec::new();
            let labels_on = v.format.data_labels;
            let id = v.id.clone();
            quick.push(
                mini_toggle("viz-labels", "Labels", labels_on)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_objects(&id, json!({"labels": {"show": !labels_on}}), cx);
                    }))
                    .into_any_element(),
            );
            let legend = v.format.legend;
            let next = match legend {
                LegendPosition::None => "top",
                LegendPosition::Top => "right",
                _ => "none",
            };
            let id = v.id.clone();
            quick.push(
                mini_toggle("viz-legend", "Legend", legend != LegendPosition::None)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_objects(&id, json!({"legend": {"position": next}}), cx);
                    }))
                    .into_any_element(),
            );
            let id = v.id.clone();
            let sort_next = if matches!(v.format.sort, SortMode::ValueAsc) {
                "value_desc"
            } else {
                "value_asc"
            };
            quick.push(
                mini_toggle("viz-sort", "Sort", true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_objects(&id, json!({"sort": {"mode": sort_next}}), cx);
                    }))
                    .into_any_element(),
            );
            let id = v.id.clone();
            let stacked = v.format.stacked;
            if matches!(
                v.kind,
                VisualKind::Column | VisualKind::Bar | VisualKind::Area
            ) {
                quick.push(
                    mini_toggle("viz-stack", "Stack", stacked)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_objects(&id, json!({"stacking": {"enabled": !stacked}}), cx);
                        }))
                        .into_any_element(),
                );
            }
            wells.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pt_1()
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(MUTED))
                            .child("Quick format"),
                    )
                    .child(div().flex().flex_wrap().gap_1().children(quick))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .pt_1()
                            .child(
                                div()
                                    .id("viz-duplicate")
                                    .h(px(22.))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .rounded(px(2.))
                                    .border_1()
                                    .border_color(rgb(BORDER_STRONG))
                                    .bg(rgb(CARD))
                                    .text_size(px(9.5))
                                    .text_color(rgb(TEXT))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(HOVER)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.act(Act::DuplicateVisual, window, cx)
                                    }))
                                    .child("Duplicate"),
                            )
                            .child(
                                div()
                                    .id("viz-delete")
                                    .h(px(22.))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .rounded(px(2.))
                                    .border_1()
                                    .border_color(rgb(BORDER_STRONG))
                                    .bg(rgb(CARD))
                                    .text_size(px(9.5))
                                    .text_color(rgb(RED))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(0xFDE7E9)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.act(Act::DeleteVisual, window, cx)
                                    }))
                                    .child("Delete"),
                            ),
                    )
                    .into_any_element(),
            );
        } else {
            wells.push(
                div()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child("Select a visual, or pick a chart above to add one."),
                    )
                    .child(
                        div()
                            .min_h(px(32.))
                            .p_2()
                            .rounded(px(2.))
                            .border_1()
                            .border_color(rgb(BORDER_STRONG))
                            .bg(rgb(0xFCFBFA))
                            .text_size(px(10.5))
                            .text_color(rgb(FAINT))
                            .child("Add data fields here"),
                    )
                    .into_any_element(),
            );
        }

        div()
            .w(px(VIZ_W))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PANE))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                pane_header("Visualizations", Icon::Chart(VisualKind::Column)).child(
                    pane_btn("hide-viz", Icon::ChevronRight, false).on_click(
                        cx.listener(|this, _, window, cx| this.act(Act::ToggleViz, window, cx)),
                    ),
                ),
            )
            .child(divider())
            .child(
                div()
                    .id("viz-body")
                    .flex_1()
                    .overflow_scroll()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(MUTED))
                            .child("BUILD VISUAL"),
                    )
                    .child(div().flex().flex_wrap().gap(px(3.)).children(gallery))
                    .children(wells),
            )
            .into_any_element()
    }

    fn fields_pane(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focus = self.search_focus.is_focused(window);
        let groups = {
            let ws = self.ws.lock().unwrap();
            let ds = ws.ds();
            let q = self.search.to_lowercase();
            let mut groups: Vec<(String, usize, Vec<FieldRow>)> = Vec::new();
            for t in &ds.tables {
                let mut rows: Vec<FieldRow> = Vec::new();
                for c in &t.columns {
                    if c.hidden {
                        continue;
                    }
                    if !q.is_empty()
                        && !c.name.to_lowercase().contains(&q)
                        && !t.name.to_lowercase().contains(&q)
                    {
                        continue;
                    }
                    rows.push(FieldRow {
                        table: t.name.clone(),
                        name: c.name.clone(),
                        spec: FieldRef::new(&t.name, &c.name).query_ref(),
                        kind: c.data_type.label().to_string(),
                        measure: false,
                    });
                }
                for m in &ds.measures {
                    if m.table().eq_ignore_ascii_case(&t.name)
                        && (q.is_empty() || m.display().to_lowercase().contains(&q))
                    {
                        rows.push(FieldRow {
                            table: t.name.clone(),
                            name: m.display().to_string(),
                            spec: m.name.clone(),
                            kind: "measure".into(),
                            measure: true,
                        });
                    }
                }
                if !rows.is_empty() {
                    groups.push((t.name.clone(), t.rows.len(), rows));
                }
            }
            groups
        };

        let mut tree: Vec<AnyElement> = Vec::new();
        for (table, rows, fields) in groups {
            let expanded = !self.expanded.contains(&format!("closed:{table}"));
            let tname = table.clone();
            let mut field_els: Vec<AnyElement> = Vec::new();
            if expanded {
                for f in fields {
                    let spec = f.spec.clone();
                    let measure = f.measure;
                    let kind = f.kind.clone();
                    field_els.push(
                        div()
                            .id(SharedString::from(format!("field-{}", f.spec)))
                            .h(px(23.))
                            .pl(px(18.))
                            .pr_2()
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.add_field(spec.clone(), measure, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when(measure, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(9.))
                                                .text_color(rgb(icons::ORANGE))
                                                .child("fx"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(if measure { 0x7A4A1E } else { TEXT }))
                                            .child(f.name.clone()),
                                    ),
                            )
                            .child(div().text_size(px(8.5)).text_color(rgb(FAINT)).child(kind))
                            .into_any_element(),
                    );
                }
            }
            let toggle_key = format!("closed:{tname}");
            let key2 = toggle_key.clone();
            let mut chev = vec![
                div()
                    .id(SharedString::from(format!("table-{tname}")))
                    .h(px(26.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(pos) = this.expanded.iter().position(|k| k == &key2) {
                            this.expanded.remove(pos);
                        } else {
                            this.expanded.push(key2.clone());
                        }
                        cx.notify();
                    }))
                    .child(chevron(expanded))
                    .child(icons::icon(
                        Icon::Chart(VisualKind::Table),
                        12.0,
                        icons::BLUE,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(tname.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(8.5))
                            .text_color(rgb(FAINT))
                            .child(format!("{rows}")),
                    )
                    .into_any_element(),
            ];
            chev.extend(field_els);
            tree.push(div().flex().flex_col().children(chev).into_any_element());
        }
        if tree.is_empty() {
            tree.push(
                div()
                    .p_2()
                    .text_size(px(10.5))
                    .text_color(rgb(FAINT))
                    .child("No fields match the search.")
                    .into_any_element(),
            );
        }

        div()
            .w(px(FIELDS_W))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PANE))
            .child(pane_header("Fields", Icon::DataView).child(
                pane_btn("hide-fields", Icon::ChevronRight, false).on_click(
                    cx.listener(|this, _, window, cx| this.act(Act::ToggleFields, window, cx)),
                ),
            ))
            .child(divider())
            .child(
                div()
                    .p_2()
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(26.))
                            .px_2()
                            .rounded(px(2.))
                            .bg(rgb(CARD))
                            .border_1()
                            .border_color(rgb(if focus { BLUE } else { BORDER_STRONG }))
                            .child(icons::icon(Icon::Search, 12.0, icons::MUTED))
                            .child(text_field(&self.search, "Search fields", focus, 20.0)),
                    ),
            )
            .child(divider())
            .child(
                div()
                    .id("fields-tree")
                    .flex_1()
                    .overflow_scroll()
                    .py_1()
                    .children(tree),
            )
            .into_any_element()
    }

    fn page_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (names, active) = {
            let ws = self.ws.lock().unwrap();
            (ws.dashboard.names(), ws.dashboard.active)
        };
        let mut tabs: Vec<AnyElement> = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let is_active = i == active;
            tabs.push(
                div()
                    .id(SharedString::from(format!("page-{i}")))
                    .h(px(PAGE_TABS_H - 2.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .bg(rgb(if is_active { CARD } else { RIBBON }))
                    .border_l_1()
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .when(is_active, |d| d.border_b_2().border_color(rgb(ACCENT)))
                    .hover(|d| d.bg(rgb(if is_active { CARD } else { HOVER })))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.act(Act::SetPage(i), window, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(if is_active { TEXT } else { MUTED }))
                            .child(name.clone()),
                    )
                    .into_any_element(),
            );
        }
        div()
            .h(px(PAGE_TABS_H))
            .w_full()
            .flex()
            .items_end()
            .bg(rgb(RIBBON))
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .w(px(150.))
                    .h_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("prev-page")
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let active = {
                                    let ws = this.ws.lock().unwrap();
                                    ws.dashboard.active
                                };
                                if active > 0 {
                                    this.act(Act::SetPage(active - 1), window, cx);
                                }
                            }))
                            .child(icons::icon(Icon::ChevronLeft, 10.0, icons::MUTED)),
                    )
                    .child(
                        div()
                            .id("next-page")
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let (active, count) = {
                                    let ws = this.ws.lock().unwrap();
                                    (ws.dashboard.active, ws.dashboard.items.len())
                                };
                                if active + 1 < count {
                                    this.act(Act::SetPage(active + 1), window, cx);
                                }
                            }))
                            .child(icons::icon(Icon::ChevronRight, 10.0, icons::MUTED)),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(MUTED))
                            .child(format!("Page {} of {}", active + 1, names.len())),
                    ),
            )
            .child(div().flex_1().h_full().flex().items_end().children(tabs))
            .child(
                div()
                    .id("add-page")
                    .h(px(PAGE_TABS_H - 2.0))
                    .w(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(|this, _, window, cx| this.act(Act::AddPage, window, cx)))
                    .child(icons::icon(Icon::Plus, 12.0, icons::MUTED)),
            )
            .into_any_element()
    }

    fn status_bar(&self, scale: f32, cx: &mut Context<Self>) -> AnyElement {
        let pct = (scale * 100.0).round() as i32;
        let hint = if !self.hint.is_empty() {
            self.hint.clone()
        } else if !self.status.is_empty() {
            self.status.clone()
        } else {
            "Ready".into()
        };
        div()
            .h(px(STATUS_H))
            .w_full()
            .flex()
            .items_center()
            .px_3()
            .gap_3()
            .bg(rgb(RIBBON))
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex_1()
                    .text_size(px(10.))
                    .text_color(rgb(MUTED))
                    .child(hint),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icons::icon(Icon::Dot, 10.0, icons::GREEN))
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(FAINT))
                            .child(format!("MCP {} · HTTP {}", self.mcp_tcp, self.mcp_http)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("zoom-out")
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.act(Act::ZoomOut, window, cx)
                                }),
                            )
                            .child(icons::icon(Icon::Minus, 10.0, icons::MUTED)),
                    )
                    .child(
                        div()
                            .id("zoom-label")
                            .w(px(64.))
                            .text_size(px(10.))
                            .text_color(rgb(TEXT))
                            .text_align(gpui::TextAlign::Center)
                            .cursor_pointer()
                            .child(format!("{pct}%"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.act(Act::Fit, window, cx)),
                            ),
                    )
                    .child(
                        div()
                            .id("zoom-in")
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.act(Act::ZoomIn, window, cx)
                                }),
                            )
                            .child(icons::icon(Icon::Plus, 10.0, icons::MUTED)),
                    )
                    .child(
                        div()
                            .id("zoom-fit")
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.act(Act::Fit, window, cx)),
                            )
                            .child(icons::icon(Icon::Fit, 12.0, icons::MUTED)),
                    ),
            )
            .into_any_element()
    }

    // ---------------------------------------------------------------------
    // Agent drawer + modal
    // ---------------------------------------------------------------------

    fn agent_drawer(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut feed: Vec<AnyElement> = Vec::new();
        for line in self.feed.iter().rev().take(8).rev() {
            let (who, color) = match line.who.as_str() {
                "you" => ("You", 0x252423),
                "agent" => ("Copilot", 0x0B6A3A),
                "error" => ("Error", RED),
                _ => ("System", MUTED),
            };
            feed.push(
                div()
                    .flex()
                    .gap_2()
                    .py(px(1.))
                    .child(
                        div()
                            .w(px(54.))
                            .text_size(px(9.5))
                            .text_color(rgb(FAINT))
                            .child(who),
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
                    .bg(rgb(CARD))
                    .border_1()
                    .border_color(rgb(BORDER_STRONG))
                    .text_size(px(10.))
                    .text_color(rgb(MUTED))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.agent_input = text.clone();
                        this.submit_agent(cx);
                    }))
                    .child(s.to_string())
                    .into_any_element(),
            );
        }
        let connect = if self.show_connect {
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| "graphcraft".into());
            vec![
                div()
                    .p_2()
                    .rounded(px(2.))
                    .bg(rgb(0xF7F6F5))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child("Connect an MCP agent"),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(MUTED))
                            .child(format!("claude mcp add graphcraft -- \"{exe}\" mcp")),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(MUTED))
                            .child(format!("HTTP JSON-RPC: http://{}/mcp", self.mcp_http)),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(MUTED))
                            .child(format!("TCP JSON lines: {}", self.mcp_tcp)),
                    )
                    .into_any_element(),
            ]
        } else {
            vec![]
        };

        div()
            .h(px(AGENT_H))
            .w_full()
            .flex()
            .bg(rgb(CARD))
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
                                    .child(icons::icon(Icon::Sparkle, 15.0, icons::YELLOW))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT))
                                            .child("Copilot"),
                                    )
                                    .child(pill("local planner · MCP ready", 0x0B6A3A, 0xE8F5EC)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        ghost_button("agent-connect", "Connect an agent").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.show_connect = !this.show_connect;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .id("agent-close")
                                            .size(px(22.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(2.))
                                            .cursor_pointer()
                                            .hover(|d| d.bg(rgb(HOVER)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.show_agent = false;
                                                cx.notify();
                                            }))
                                            .child(icons::icon(Icon::Close, 11.0, icons::MUTED)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("agent-feed")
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
                                        28.0,
                                    )),
                            )
                            .child(
                                div()
                                    .id("agent-send")
                                    .h(px(28.))
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .rounded(px(2.))
                                    .bg(rgb(ACCENT))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(0xF6D45E)))
                                    .on_click(cx.listener(|this, _, _, cx| this.submit_agent(cx)))
                                    .child("Send"),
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
                    .child(div().text_size(px(9.5)).text_color(rgb(FAINT)).child("TRY"))
                    .child(div().flex().flex_wrap().gap_1().children(suggestions))
                    .children(connect)
                    .into_any_element(),
            )
            .into_any_element()
    }

    fn modal_overlay(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(modal) = &self.modal else {
            return div().into_any_element();
        };
        let kind = modal.kind;
        let name_focused = modal.focus.is_focused(window);
        let expr_focused = modal.expr_focus.is_focused(window);
        let name = modal.name.clone();
        let expr = modal.expr.clone();
        let result = modal.result.clone();
        let agg = modal.agg;
        let chosen = modal.column.clone();
        let chosen_table = modal.table.clone();
        let name_focus = modal.focus.clone();
        let expr_focus = modal.expr_focus.clone();
        let (numeric_columns, tables, refs): (Vec<FieldRef>, Vec<String>, Vec<(String, String)>) = {
            let ws = self.ws.lock().unwrap();
            let ds = ws.ds();
            let numeric = ds
                .fields()
                .filter(|(_, c)| c.data_type.is_numeric())
                .take(24)
                .map(|(t, c)| FieldRef::new(&t.name, &c.name))
                .collect();
            let tables = ds.tables.iter().map(|t| t.name.clone()).collect();
            // Insertable references: measures first, then columns.
            let mut refs: Vec<(String, String)> = ds
                .measures
                .iter()
                .map(|m| (format!("[{}]", m.display()), format!("ƒx {}", m.display())))
                .collect();
            refs.extend(ds.fields().filter(|(_, c)| !c.hidden).map(|(t, c)| {
                let tbl = if t.name.contains(' ') { format!("'{}'", t.name) } else { t.name.clone() };
                (format!("{tbl}[{}]", c.name), format!("{}.{}", t.name, c.name))
            }));
            (numeric, tables, refs)
        };

        let chip = |id: SharedString, label: String, active: bool| {
            div()
                .id(id)
                .h(px(22.))
                .px_2()
                .flex()
                .items_center()
                .rounded(px(2.))
                .border_1()
                .border_color(rgb(if active { BLUE } else { BORDER_STRONG }))
                .bg(rgb(if active { 0xEFF6FF } else { CARD }))
                .text_size(px(10.))
                .text_color(rgb(TEXT))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(HOVER)))
                .child(label)
        };
        let label = |t: &'static str| div().text_size(px(10.)).text_color(rgb(MUTED)).child(t);

        // Mode tabs for measures: DAX formula or quick aggregation.
        let mut tabs: Vec<AnyElement> = Vec::new();
        if matches!(kind, ModalKind::Measure | ModalKind::QuickMeasure) {
            for (k, text) in [(ModalKind::Measure, "DAX formula"), (ModalKind::QuickMeasure, "Quick measure")] {
                tabs.push(
                    chip(SharedString::from(format!("mtab-{text}")), text.to_string(), kind == k)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(m) = &mut this.modal {
                                m.kind = k;
                            }
                            this.modal_error.clear();
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        let key_handler = |target_expr: bool| {
            cx.listener(move |this: &mut Self, ev: &KeyDownEvent, _, cx| {
                let k = &ev.keystroke;
                let Some(m) = &mut this.modal else { return };
                let field = if target_expr { &mut m.expr } else { &mut m.name };
                if k.key == "backspace" {
                    field.pop();
                } else if k.key == "enter" && !k.modifiers.shift {
                    this.submit_measure(cx);
                    return;
                } else if k.key == "enter" {
                    field.push('\n');
                } else if k.key == "tab" {
                    field.push_str("    ");
                } else if let Some(ch) = &k.key_char {
                    if !k.modifiers.control && !k.modifiers.platform {
                        field.push_str(ch);
                    }
                }
                cx.notify();
            })
        };

        let mut body = div().p_3().flex().flex_col().gap_3();
        if !tabs.is_empty() {
            body = body.child(div().flex().gap_1().children(tabs));
        }
        if kind != ModalKind::Query {
            let nf = name_focus.clone();
            body = body.child(
                div().flex().flex_col().gap_1().child(label("Name")).child(
                    div()
                        .track_focus(&name_focus)
                        .on_key_down(key_handler(false))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, window, cx| {
                            nf.focus(window);
                            cx.notify();
                        }))
                        .child(text_field(
                            &name,
                            if kind == ModalKind::Column { "e.g. Margin" } else { "e.g. Total Margin" },
                            name_focused,
                            28.0,
                        )),
                ),
            );
        }
        if matches!(kind, ModalKind::Measure | ModalKind::Column) {
            let mut table_chips: Vec<AnyElement> = Vec::new();
            for t in &tables {
                let t2 = t.clone();
                table_chips.push(
                    chip(SharedString::from(format!("mtbl-{t}")), t.clone(), chosen_table.as_deref() == Some(t.as_str()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(m) = &mut this.modal {
                                m.table = Some(t2.clone());
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label(if kind == ModalKind::Column { "Table (row context)" } else { "Home table" }))
                    .child(div().flex().flex_wrap().gap_1().children(table_chips)),
            );
        }
        if kind != ModalKind::QuickMeasure {
            let ef = expr_focus.clone();
            let placeholder = match kind {
                ModalKind::Column => "Sales[Total Sales] - Sales[Total Cost]   ·   RELATED(Product[Product Category])",
                ModalKind::Query => "CALCULATE([Total Sales], 'Calendar'[Year] = 2024)",
                _ => "CALCULATE([Total Sales], SAMEPERIODLASTYEAR('Calendar'[Date]))",
            };
            let shown = if expr.is_empty() {
                div().text_color(rgb(FAINT)).child(placeholder)
            } else {
                div().text_color(rgb(TEXT)).child(expr.clone())
            };
            let mut ref_chips: Vec<AnyElement> = Vec::new();
            for (insert, text) in refs.iter().take(60) {
                let ins = insert.clone();
                ref_chips.push(
                    chip(SharedString::from(format!("mref-{text}")), text.clone(), false)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(m) = &mut this.modal {
                                m.expr.push_str(&ins);
                                m.expr_focus.focus(window);
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            body = body
                .child(
                    div().flex().flex_col().gap_1().child(label("DAX")).child(
                        div()
                            .track_focus(&expr_focus)
                            .on_key_down(key_handler(true))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, window, cx| {
                                ef.focus(window);
                                cx.notify();
                            }))
                            .min_h(px(72.))
                            .p_2()
                            .rounded(px(2.))
                            .border_1()
                            .border_color(rgb(if expr_focused { BLUE } else { BORDER_STRONG }))
                            .bg(rgb(CARD))
                            .text_size(px(12.))
                            .font_family("Consolas")
                            .cursor(gpui::CursorStyle::IBeam)
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .child(shown)
                            .when(expr_focused, |d| d.child(div().w(px(1.)).h(px(15.)).bg(rgb(TEXT)))),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(label("Insert a field or measure"))
                        .child(
                            div()
                                .id("mrefs")
                                .max_h(px(96.))
                                .overflow_scroll()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .children(ref_chips),
                        ),
                );
            if kind == ModalKind::Query && !result.is_empty() {
                body = body.child(
                    div().flex().flex_col().gap_1().child(label("Result")).child(
                        div()
                            .id("mresult")
                            .max_h(px(160.))
                            .overflow_scroll()
                            .p_2()
                            .bg(rgb(0xF7F6F5))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .text_size(px(11.))
                            .font_family("Consolas")
                            .text_color(rgb(TEXT))
                            .children(result.lines().map(|l| div().child(l.to_string()))),
                    ),
                );
            }
        } else {
            let mut agg_chips: Vec<AnyElement> = Vec::new();
            for (i, (text, _)) in AGGREGATIONS.iter().enumerate() {
                agg_chips.push(
                    chip(SharedString::from(format!("agg-{text}")), text.to_string(), i == agg)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(m) = &mut this.modal {
                                m.agg = i;
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            let mut cols: Vec<AnyElement> = Vec::new();
            for c in numeric_columns {
                let active = chosen.as_ref() == Some(&c);
                let c2 = c.clone();
                cols.push(
                    chip(SharedString::from(format!("mcol-{}", c.query_ref())), c.query_ref(), active)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(m) = &mut this.modal {
                                m.column = Some(c2.clone());
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            body = body
                .child(div().flex().flex_col().gap_1().child(label("Aggregation")).child(div().flex().flex_wrap().gap_1().children(agg_chips)))
                .child(
                    div().flex().flex_col().gap_1().child(label("Numeric column")).child(
                        div().id("mcols").max_h(px(168.)).overflow_scroll().flex().flex_wrap().gap_1().children(cols),
                    ),
                );
        }
        let error = self.modal_error.clone();
        if !error.is_empty() {
            body = body.child(div().text_size(px(10.5)).text_color(rgb(RED)).child(error));
        }
        let (title, cta) = match kind {
            ModalKind::Measure => ("New measure", "Create"),
            ModalKind::QuickMeasure => ("New quick measure", "Create"),
            ModalKind::Column => ("New calculated column", "Create"),
            ModalKind::Query => ("DAX query", "Run"),
        };

        div()
            .absolute()
            .left_0()
            .top_0()
            .w_full()
            .h_full()
            .bg(gpui::rgba(0x25242366))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(620.))
                    .bg(rgb(CARD))
                    .border_1()
                    .border_color(rgb(BORDER_STRONG))
                    .rounded(px(2.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(40.))
                            .px_3()
                            .flex()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child(title))
                            .child(
                                div()
                                    .id("modal-close")
                                    .size(px(22.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(HOVER)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    }))
                                    .child(icons::icon(Icon::Close, 11.0, icons::MUTED)),
                            ),
                    )
                    .child(body)
                    .child(
                        div()
                            .h(px(46.))
                            .px_3()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .border_t_1()
                            .border_color(rgb(BORDER))
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(rgb(FAINT))
                                    .child(if kind == ModalKind::QuickMeasure { "" } else { "Enter to submit · Shift+Enter for a new line · every edit is undoable" }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(ghost_button("measure-cancel", "Close").on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })))
                                    .child(
                                        div()
                                            .id("measure-create")
                                            .h(px(26.))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .rounded(px(2.))
                                            .bg(rgb(ACCENT))
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT))
                                            .cursor_pointer()
                                            .hover(|d| d.bg(rgb(0xF6D45E)))
                                            .on_click(cx.listener(|this, _, _, cx| this.submit_measure(cx)))
                                            .child(cta),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

struct FieldRow {
    #[allow(dead_code)]
    table: String,
    name: String,
    spec: String,
    kind: String,
    measure: bool,
}

fn summarize_values(values: &[graphcraft_core::value::Value]) -> String {
    let names: Vec<String> = values.iter().take(3).map(|v| v.as_text()).collect();
    if values.len() > 3 {
        format!("{}, +{} more", names.join(", "), values.len() - 3)
    } else {
        names.join(", ")
    }
}

fn ghost_button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(20.))
        .px_2()
        .flex()
        .items_center()
        .rounded(px(2.))
        .text_size(px(9.5))
        .text_color(rgb(MUTED))
        .cursor_pointer()
        .hover(|d| d.bg(rgb(HOVER)).text_color(rgb(TEXT)))
        .child(label)
}

fn mini_toggle(id: &'static str, label: &'static str, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(22.))
        .px_2()
        .flex()
        .items_center()
        .rounded(px(2.))
        .border_1()
        .border_color(rgb(if active { BLUE } else { BORDER_STRONG }))
        .bg(rgb(if active { 0xEFF6FF } else { CARD }))
        .text_size(px(9.5))
        .text_color(rgb(TEXT))
        .cursor_pointer()
        .hover(|d| d.bg(rgb(HOVER)))
        .child(label)
}

impl Render for AppState {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame(window);
        let main = match self.view {
            MainView::Report => self.report_view(frame, window, cx),
            MainView::Data => self.data_view(frame, cx),
            MainView::Model => self.model_view(frame, cx),
        };
        let hover_el = self.hover.as_ref().map(|h| {
            div()
                .absolute()
                .left(px(f32::from(h.at.x) + 14.0))
                .top(px(f32::from(h.at.y) + 16.0))
                .max_w(px(260.))
                .p_2()
                .rounded(px(2.))
                .bg(rgb(CARD))
                .border_1()
                .border_color(rgb(BORDER_STRONG))
                .text_size(px(10.))
                .text_color(rgb(TEXT))
                .child(h.text.replace('\n', "  ·  "))
        });

        let zoom = self.zoom.unwrap_or(self.last_fit);
        let panes = div()
            .flex()
            .when(self.show_filters, |d| d.child(self.filters_pane(cx)))
            .when(self.show_viz, |d| d.child(self.viz_pane(cx)))
            .when(self.show_fields, |d| d.child(self.fields_pane(window, cx)));

        let body = div()
            .flex()
            .flex_1()
            .overflow_hidden()
            .child(self.rail(cx))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(main)
                    .child(self.page_tabs(cx)),
            )
            .child(panes);

        let agent = if self.show_agent {
            self.agent_drawer(window, cx)
        } else {
            div().into_any_element()
        };

        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .w(px(frame.vw))
            .h(px(frame.vh))
            .overflow_hidden()
            .bg(rgb(RIBBON))
            .text_color(rgb(TEXT))
            .font_family("Segoe UI")
            .text_size(px(11.))
            .child(self.title_strip(window, cx))
            .child(self.ribbon(cx))
            .child(body)
            .child(agent)
            .child(self.status_bar(zoom, cx));

        if self.modal.is_some() {
            root = root.child(self.modal_overlay(window, cx));
        }
        if let Some(h) = hover_el {
            root = root.child(h);
        }
        root
    }
}

pub fn open_window(
    ws: Arc<Mutex<Workspace>>,
    tcp: String,
    http: String,
    start_copilot: bool,
    start_selected: Option<String>,
    cx: &mut App,
) {
    let bounds = gpui::Bounds::centered(None, size(px(2400.), px(1320.)), cx);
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
            let state = cx
                .new(|cx| AppState::new(ws, tcp, http, start_copilot, start_selected, window, cx));
            state
        },
    )
    .expect("open GraphCraft window");
    cx.activate(true);
}
