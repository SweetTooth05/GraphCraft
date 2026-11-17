//! Workspace: datasets + dashboard + reversible action log.
//!
//! Every mutation goes through `apply`, which snapshots the dashboard, records
//! who changed what and why, and bumps the revision. That is what makes an
//! agent a first-class user: its edits are inspectable, attributable and
//! undoable exactly like a human's.

use crate::audit::{Finding, audit};
use crate::dashboard::{Dashboard, Pages, Selection};
use crate::dataset::{Dataset, FieldRef, demo_dataset};
use crate::layout::{build_dashboard, build_visual};
use crate::query::{DataView, MeasureRef};
use crate::scene::Scene;
use crate::theme::Theme;
use crate::value::now_millis;
use crate::visual::{Binding, Bound, Format, Role, Visual, VisualKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActionRecord {
    pub seq: u64,
    pub at: i64,
    /// `human`, `agent` or `system`.
    pub actor: String,
    pub actor_name: String,
    pub tool: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    pub revision: u64,
    #[serde(default)]
    pub undone: bool,
}

/// One undo entry. Model (dataset) edits also snapshot the datasets, so
/// creating a measure or applying a Power Query step is undoable too.
#[derive(Clone, Debug)]
struct Snapshot {
    pages: Pages,
    revision: u64,
    model: Option<(Vec<Dataset>, usize)>,
}

/// Memoised DataViews keyed by a fingerprint of everything a visual's query
/// depends on. Moving or resizing a visual never re-runs its query.
#[derive(Default)]
struct ViewCache(std::sync::Mutex<rustc_hash::FxHashMap<String, (u64, DataView)>>);

impl Clone for ViewCache {
    fn clone(&self) -> Self {
        ViewCache::default()
    }
}

impl std::fmt::Debug for ViewCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ViewCache")
    }
}

/// `io::Write` adapter that feeds serde output straight into a hasher.
struct HashWriter<'a>(&'a mut rustc_hash::FxHasher);

impl std::io::Write for HashWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use std::hash::Hasher;
        self.0.write(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn hash_into<T: Serialize>(h: &mut rustc_hash::FxHasher, v: &T) {
    let _ = serde_json::to_writer(HashWriter(h), v);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    pub datasets: Vec<Dataset>,
    pub active_dataset: usize,
    pub dashboard: Pages,
    #[serde(default)]
    pub actions: Vec<ActionRecord>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(skip)]
    undo_stack: std::collections::VecDeque<Snapshot>,
    #[serde(skip)]
    redo_stack: Vec<Snapshot>,
    #[serde(skip)]
    next_seq: u64,
    #[serde(skip)]
    path: Option<String>,
    #[serde(skip)]
    view_cache: ViewCache,
}

const UNDO_LIMIT: usize = 100;

impl Workspace {
    pub fn demo() -> Workspace {
        let ds = demo_dataset();
        let mut pages = Pages::new(demo_dashboard());
        pages.items.push(demo_deep_dive());
        Workspace {
            name: "Contoso Sales".into(),
            datasets: vec![ds],
            active_dataset: 0,
            dashboard: pages,
            actions: vec![ActionRecord {
                seq: 1,
                at: now_millis(),
                actor: "system".into(),
                actor_name: "GraphCraft".into(),
                tool: "graphcraft_open_demo".into(),
                summary: "Opened the Contoso Sales demo dashboard".into(),
                rationale: Some("Starter dashboard shipped with the app".into()),
                revision: 1,
                undone: false,
            }],
            revision: 1,
            created_at: now_millis(),
            updated_at: now_millis(),
            undo_stack: Default::default(),
            redo_stack: vec![],
            next_seq: 2,
            path: None,
            view_cache: Default::default(),
        }
    }

    pub fn ds_mut(&mut self) -> &mut Dataset {
        let i = self.active_dataset.min(self.datasets.len() - 1);
        &mut self.datasets[i]
    }

    pub fn ds(&self) -> &Dataset {
        &self.datasets[self.active_dataset.min(self.datasets.len() - 1)]
    }

    pub fn theme(&self) -> Theme {
        Theme::named(&self.dashboard.theme)
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub fn set_path(&mut self, p: Option<String>) {
        self.path = p;
    }

    /// Mutate the dashboard through the action log.
    pub fn apply<F, T>(
        &mut self,
        actor: &str,
        tool: &str,
        summary: impl Into<String>,
        rationale: Option<String>,
        f: F,
    ) -> Result<T, String>
    where
        F: FnOnce(&mut Workspace) -> Result<T, String>,
    {
        self.apply_inner(false, actor, tool, summary.into(), rationale, f)
    }

    /// Like `apply`, for edits to the data model (measures, columns, steps,
    /// relationships, tables): the datasets are snapshotted for undo too.
    pub fn apply_model<F, T>(
        &mut self,
        actor: &str,
        tool: &str,
        summary: impl Into<String>,
        rationale: Option<String>,
        f: F,
    ) -> Result<T, String>
    where
        F: FnOnce(&mut Workspace) -> Result<T, String>,
    {
        self.apply_inner(true, actor, tool, summary.into(), rationale, f)
    }

    fn snapshot(&self, model: bool) -> Snapshot {
        Snapshot {
            pages: self.dashboard.clone(),
            revision: self.revision,
            model: model.then(|| (self.datasets.clone(), self.active_dataset)),
        }
    }

    fn apply_inner<F, T>(
        &mut self,
        model: bool,
        actor: &str,
        tool: &str,
        summary: String,
        rationale: Option<String>,
        f: F,
    ) -> Result<T, String>
    where
        F: FnOnce(&mut Workspace) -> Result<T, String>,
    {
        let before = self.snapshot(model);
        let result = match f(self) {
            Ok(r) => r,
            Err(e) => {
                // Failed edits leave no trace.
                self.dashboard = before.pages;
                if let Some((ds, active)) = before.model {
                    self.datasets = ds;
                    self.active_dataset = active;
                }
                return Err(e);
            }
        };
        self.undo_stack.push_back(before);
        while self.undo_stack.len() > UNDO_LIMIT {
            self.undo_stack.pop_front();
        }
        self.redo_stack.clear();
        self.revision += 1;
        self.updated_at = now_millis();
        self.actions.push(ActionRecord {
            seq: self.next_seq,
            at: now_millis(),
            actor: actor.into(),
            actor_name: if actor == "agent" {
                "Agent".into()
            } else if actor == "human" {
                "You".into()
            } else {
                "System".into()
            },
            tool: tool.into(),
            summary,
            rationale,
            revision: self.revision,
            undone: false,
        });
        self.next_seq += 1;
        Ok(result)
    }

    fn restore(&mut self, snap: Snapshot) {
        self.dashboard = snap.pages;
        self.revision = snap.revision;
        if let Some((ds, active)) = snap.model {
            self.datasets = ds;
            self.active_dataset = active.min(self.datasets.len().saturating_sub(1));
        }
        self.updated_at = now_millis();
    }

    pub fn undo(&mut self) -> Result<String, String> {
        let Some(snap) = self.undo_stack.pop_back() else {
            return Err("nothing to undo".into());
        };
        self.redo_stack.push(self.snapshot(snap.model.is_some()));
        let summary = self
            .actions
            .iter()
            .rposition(|a| a.revision == self.revision && !a.undone)
            .map(|i| {
                self.actions[i].undone = true;
                self.actions[i].summary.clone()
            })
            .unwrap_or_else(|| format!("revision {}", self.revision));
        self.restore(snap);
        Ok(format!("Undid: {summary}"))
    }

    pub fn redo(&mut self) -> Result<String, String> {
        let Some(snap) = self.redo_stack.pop() else {
            return Err("nothing to redo".into());
        };
        self.undo_stack.push_back(self.snapshot(snap.model.is_some()));
        self.restore(snap);
        Ok("Redo applied".into())
    }

    /// Fingerprint of the model-level inputs every query depends on.
    fn model_key(&self) -> u64 {
        use std::hash::Hasher;
        let ds = self.ds();
        let mut h = rustc_hash::FxHasher::default();
        h.write_u64(crate::model::fingerprint(ds));
        h.write_usize(self.active_dataset);
        hash_into(&mut h, &ds.measures);
        hash_into(&mut h, &self.dashboard.filters);
        h.write_u8(self.dashboard.cross_filter_enabled as u8);
        hash_into(&mut h, &self.dashboard.selection);
        h.finish()
    }

    pub fn views(&self) -> Vec<(String, DataView)> {
        use std::hash::Hasher;
        let ds = self.ds();
        let sel = if self.dashboard.cross_filter_enabled {
            self.dashboard.selection.as_ref()
        } else {
            None
        };
        let model_key = self.model_key();
        let page_filters = &self.dashboard.filters;
        // Slicers filter every other visual on the page.
        let slicers: Vec<(&str, crate::query::Filter)> = self
            .dashboard
            .visuals
            .iter()
            .filter_map(|v| v.slicer_filter().map(|f| (v.id.as_str(), f)))
            .collect();
        let mut cache = self.view_cache.0.lock().unwrap();
        let out: Vec<(String, DataView)> = self
            .dashboard
            .visuals
            .iter()
            .filter_map(|v| {
                let mut extra: Vec<crate::query::Filter> = page_filters.clone();
                extra.extend(
                    slicers
                        .iter()
                        .filter(|(id, _)| *id != v.id)
                        .map(|(_, f)| f.clone()),
                );
                let mut h = rustc_hash::FxHasher::default();
                h.write_u64(model_key);
                hash_into(&mut h, &(&v.id, &v.kind, &v.bindings, &v.format, &v.filters, &extra));
                let key = h.finish();
                if let Some((k, dv)) = cache.get(&v.id) {
                    if *k == key {
                        return Some((v.id.clone(), dv.clone()));
                    }
                }
                let dv = if extra.is_empty() {
                    v.data_view(ds, sel)
                } else {
                    // Page and slicer filters apply on top of the visual's own.
                    let mut visual = v.clone();
                    extra.extend(visual.filters.iter().cloned());
                    visual.filters = extra;
                    visual.data_view(ds, sel)
                }
                .ok()?;
                cache.insert(v.id.clone(), (key, dv.clone()));
                Some((v.id.clone(), dv))
            })
            .collect();
        // Drop entries for visuals that no longer exist on this page.
        if cache.len() > out.len() * 4 + 32 {
            cache.retain(|id, _| out.iter().any(|(i, _)| i == id));
        }
        out
    }

    pub fn view_map(&self) -> HashMap<String, DataView> {
        self.views().into_iter().collect()
    }

    pub fn scene(&self, width: f32, height: f32) -> Scene {
        let theme = self.theme();
        let views = self.views();
        build_dashboard(
            &self.dashboard.visuals,
            &views,
            &theme,
            width,
            height,
            &theme.background,
        )
    }

    pub fn visual_scene(&self, id: &str, width: f32, height: f32) -> Result<Scene, String> {
        let v = self
            .dashboard
            .get(id)
            .ok_or_else(|| format!("no visual {id}"))?;
        let dv = v
            .data_view(self.ds(), self.dashboard.selection.as_ref())
            .map_err(|e| format!("{e}"))?;
        Ok(build_visual(v, &dv, &self.theme(), width, height))
    }

    pub fn audit(&self) -> Vec<Finding> {
        audit(&self.dashboard, self.ds(), &self.view_map(), &self.theme())
    }

    pub fn set_selection(&mut self, sel: Option<Selection>) {
        self.dashboard.selection = sel;
        self.updated_at = now_millis();
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| format!("write {}: {e}", path.display()))?;
        self.path = Some(path.to_string_lossy().to_string());
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Workspace, String> {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let mut ws: Workspace = serde_json::from_str(&text).map_err(|e| format!("parse: {e}"))?;
        for ds in &mut ws.datasets {
            ds.restore_types();
        }
        ws.path = Some(path.to_string_lossy().to_string());
        if ws.next_seq == 0 {
            ws.next_seq = ws.actions.iter().map(|a| a.seq).max().unwrap_or(1) + 1;
        }
        Ok(ws)
    }
}

/// The starter dashboard, built with the same public model an agent uses.
pub fn demo_dashboard() -> Dashboard {
    let mut d = Dashboard {
        name: "Sales overview".into(),
        canvas_width: 1180.0,
        canvas_height: 760.0,
        theme: "powerbi".into(),
        ..Default::default()
    };

    let mut add = |kind: VisualKind,
                   title: &str,
                   x: f32,
                   y: f32,
                   w: f32,
                   h: f32,
                   bindings: Vec<(Role, Bound)>,
                   f: Option<Format>| {
        let id = d.new_id();
        d.visuals.push(Visual {
            id,
            kind,
            title: title.into(),
            bindings: bindings
                .into_iter()
                .map(|(role, bound)| Binding { role, bound })
                .collect(),
            format: f.unwrap_or_default(),
            x,
            y,
            w,
            h,
            note: None,
            filters: vec![],
        });
    };

    let measure = |name: &str| Bound::Measure {
        measure: MeasureRef::Named(name.into()),
    };
    let dim = |t: &str, c: &str| Bound::Field {
        field: FieldRef::new(t, c),
    };

    add(
        VisualKind::Kpi,
        "Total sales",
        16.0,
        16.0,
        250.0,
        110.0,
        vec![
            (Role::Values, measure("Sales.Total Sales")),
            (Role::Values, measure("Sales.Total Cost")),
        ],
        Some(Format {
            show_title: true,
            title: Some("Total sales".into()),
            ..Default::default()
        }),
    );

    add(
        VisualKind::Card,
        "Margin %",
        282.0,
        16.0,
        250.0,
        110.0,
        vec![(Role::Values, measure("Sales.Total Margin %"))],
        None,
    );

    add(
        VisualKind::Line,
        "Revenue by month",
        548.0,
        16.0,
        616.0,
        258.0,
        vec![
            (Role::Category, dim("Calendar", "Month")),
            (Role::Series, dim("Calendar", "Year")),
            (Role::Values, measure("Sales.Total Sales")),
        ],
        Some(Format {
            sort: crate::visual::SortMode::CategoryAsc,
            sort_by_field: Some(FieldRef::new("Calendar", "Month Index")),
            legend: crate::visual::LegendPosition::Top,
            show_points: false,
            ..Default::default()
        }),
    );

    add(
        VisualKind::Column,
        "Revenue by continent",
        16.0,
        142.0,
        516.0,
        258.0,
        vec![
            (Role::Category, dim("Territory", "Continent")),
            (Role::Values, measure("Sales.Total Sales")),
        ],
        Some(Format {
            data_labels: true,
            legend: crate::visual::LegendPosition::None,
            ..Default::default()
        }),
    );

    add(
        VisualKind::Bar,
        "Top subcategories",
        16.0,
        416.0,
        516.0,
        328.0,
        vec![
            (Role::Category, dim("Product", "Product Subcategory")),
            (Role::Values, measure("Sales.Total Sales")),
        ],
        Some(Format {
            top_n: Some(9),
            others: true,
            legend: crate::visual::LegendPosition::None,
            ..Default::default()
        }),
    );

    add(
        VisualKind::Donut,
        "Mix by category",
        540.0,
        290.0,
        256.0,
        454.0,
        vec![
            (Role::Category, dim("Product", "Product Category")),
            (Role::Values, measure("Sales.Total Sales")),
        ],
        Some(Format {
            legend: crate::visual::LegendPosition::Right,
            data_labels: true,
            ..Default::default()
        }),
    );

    add(
        VisualKind::Table,
        "Country detail",
        812.0,
        290.0,
        352.0,
        454.0,
        vec![
            (Role::Category, dim("Territory", "Country")),
            (Role::Values, measure("Sales.Total Sales")),
            (Role::Values, measure("Sales.Total Margin %")),
            (Role::Values, measure("Sales.Order Quantity")),
        ],
        Some(Format {
            sort: crate::visual::SortMode::ValueDesc,
            ..Default::default()
        }),
    );

    d
}

/// Second demo page: slicer, DAX time intelligence, matrix with conditional
/// formatting and the rest of the core visual set.
pub fn demo_deep_dive() -> Dashboard {
    let mut d = Dashboard {
        name: "Deep dive".into(),
        canvas_width: 1180.0,
        canvas_height: 760.0,
        theme: "powerbi".into(),
        ..Default::default()
    };
    let measure = |name: &str| Bound::Measure {
        measure: MeasureRef::Named(name.into()),
    };
    let dim = |t: &str, c: &str| Bound::Field {
        field: FieldRef::new(t, c),
    };
    let mut add = |kind: VisualKind, title: &str, rect: (f32, f32, f32, f32), bindings: Vec<(Role, Bound)>, f: Format| {
        let id = d.new_id();
        d.visuals.push(Visual {
            id,
            kind,
            title: title.into(),
            bindings: bindings.into_iter().map(|(role, bound)| Binding { role, bound }).collect(),
            format: f,
            x: rect.0,
            y: rect.1,
            w: rect.2,
            h: rect.3,
            note: None,
            filters: vec![],
        });
    };
    let fmt = Format::default;
    add(VisualKind::Slicer, "Continent", (16.0, 16.0, 200.0, 420.0), vec![(Role::Category, dim("Territory", "Continent"))], fmt());
    add(
        VisualKind::MultiRowCard,
        "Headline",
        (232.0, 16.0, 440.0, 170.0),
        vec![
            (Role::Values, measure("Sales.Total Sales")),
            (Role::Values, measure("Sales.Total Margin %")),
            (Role::Values, measure("Sales.Avg Order Value")),
        ],
        fmt(),
    );
    add(
        VisualKind::Gauge,
        "2024 YTD vs last year",
        (688.0, 16.0, 220.0, 170.0),
        vec![(Role::Values, measure("Sales.Sales YTD")), (Role::Values, measure("Sales.Sales PY"))],
        fmt(),
    );
    add(
        VisualKind::Funnel,
        "Units by line",
        (924.0, 16.0, 240.0, 170.0),
        vec![(Role::Category, dim("Product", "Product Subcategory")), (Role::Values, measure("Sales.Order Quantity"))],
        fmt(),
    );
    add(
        VisualKind::Combo,
        "Revenue and margin % by month",
        (232.0, 202.0, 440.0, 234.0),
        vec![
            (Role::Category, dim("Calendar", "Month")),
            (Role::Values, measure("Sales.Total Sales")),
            (Role::Values, measure("Sales.Total Margin %")),
        ],
        Format {
            sort: crate::visual::SortMode::CategoryAsc,
            sort_by_field: Some(FieldRef::new("Calendar", "Month Index")),
            ..fmt()
        },
    );
    add(
        VisualKind::Waterfall,
        "Margin contribution by brand",
        (688.0, 202.0, 476.0, 234.0),
        vec![(Role::Category, dim("Product", "Product Category")), (Role::Values, measure("Sales.Total Margin"))],
        Format {
            data_labels: true,
            ..fmt()
        },
    );
    add(
        VisualKind::Matrix,
        "Revenue by continent and year",
        (16.0, 452.0, 656.0, 292.0),
        vec![
            (Role::Category, dim("Territory", "Continent")),
            (Role::Series, dim("Calendar", "Year")),
            (Role::Values, measure("Sales.Total Sales")),
        ],
        Format {
            color_scale: true,
            sort: crate::visual::SortMode::CategoryAsc,
            ..fmt()
        },
    );
    add(
        VisualKind::Treemap,
        "Revenue by product",
        (688.0, 452.0, 476.0, 292.0),
        vec![(Role::Category, dim("Product", "Product")), (Role::Values, measure("Sales.Total Sales"))],
        fmt(),
    );
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_survive_save_and_load() {
        let mut ws = Workspace::demo();
        let dir = std::env::temp_dir().join("graphcraft-dates-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ws.json");
        ws.save(&path).unwrap();
        let loaded = Workspace::load(&path).unwrap();
        let cal = loaded.ds().table("Calendar").unwrap();
        assert!(matches!(cal.rows[0][0], crate::value::Value::Date(_)));
        let ytd = crate::dax_eval::evaluate(loaded.ds(), "[Sales YTD]", &[]).unwrap();
        let orig = crate::dax_eval::evaluate(ws.ds(), "[Sales YTD]", &[]).unwrap();
        assert!((ytd.as_f64().unwrap() - orig.as_f64().unwrap()).abs() < 1e-6);
        assert!(ytd.as_f64().unwrap() > 1.0);
    }

    #[test]
    fn slicer_rows_are_hit_targets() {
        let mut ws = Workspace::demo();
        ws.dashboard.set_active(1).unwrap();
        let scene = ws.scene(1180.0, 760.0);
        let h = scene
            .hit_at(crate::scene::Point::new(72.0, 98.0))
            .expect("a hit on the slicer's second row");
        assert_eq!(h.visual_id, "v1");
        assert_eq!(h.category.as_deref(), Some("Europe"));
    }

    #[test]
    fn deep_dive_page_renders() {
        let mut ws = Workspace::demo();
        ws.dashboard.set_active(1).unwrap();
        let views = ws.views();
        assert_eq!(views.len(), ws.dashboard.visuals.len(), "every visual answers");
        for (id, dv) in &views {
            assert!(dv.warnings.is_empty(), "{id}: {:?}", dv.warnings);
        }
        let scene = ws.scene(1180.0, 760.0);
        assert!(scene.hits.len() > 30);
        assert!(!ws.audit().iter().any(|f| f.code == "overlapping-visuals"));
    }

    #[test]
    fn demo_dashboard_renders_every_visual() {
        let ws = Workspace::demo();
        let views = ws.views();
        assert_eq!(views.len(), ws.dashboard.visuals.len());
        for (id, dv) in &views {
            assert!(!dv.columns.is_empty(), "{id} has no columns");
        }
        let scene = ws.scene(1180.0, 760.0);
        assert!(scene.items.len() > 50);
        assert!(scene.hits.len() > 10);
    }

    #[test]
    fn actions_are_undoable() {
        let mut ws = Workspace::demo();
        let before = ws.dashboard.visuals.len();
        ws.apply(
            "agent",
            "graphcraft_delete_visual",
            "Deleted v2",
            None,
            |w| {
                w.dashboard.visuals.retain(|v| v.id != "v2");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(ws.dashboard.visuals.len(), before - 1);
        assert_eq!(ws.actions.last().unwrap().actor, "agent");
        ws.undo().unwrap();
        assert_eq!(ws.dashboard.visuals.len(), before);
        ws.redo().unwrap();
        assert_eq!(ws.dashboard.visuals.len(), before - 1);
    }

    #[test]
    fn selection_cross_highlights() {
        let mut ws = Workspace::demo();
        let v = ws
            .dashboard
            .visuals
            .iter()
            .find(|v| v.kind == VisualKind::Column)
            .unwrap()
            .clone();
        let sel = ws.dashboard.selection_for(&v, "Europe").unwrap();
        ws.set_selection(Some(sel));
        let views = ws.view_map();
        // Every other visual receives highlights; the source keeps its totals.
        let line = ws
            .dashboard
            .visuals
            .iter()
            .find(|x| x.kind == VisualKind::Line)
            .unwrap();
        let dv = views.get(&line.id).unwrap();
        assert!(
            dv.series
                .iter()
                .any(|s| s.highlights.iter().any(|h| h.is_some()))
        );
        let own = views.get(&v.id).unwrap();
        assert!(own.series.iter().all(|s| s.highlights.is_empty()));
    }

    #[test]
    fn save_and_load_roundtrip() {
        let mut ws = Workspace::demo();
        let dir = std::env::temp_dir().join("graphcraft-ws-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ws.json");
        ws.save(&path).unwrap();
        let ws2 = Workspace::load(&path).unwrap();
        assert_eq!(ws2.dashboard.visuals.len(), ws.dashboard.visuals.len());
        assert_eq!(ws2.datasets.len(), 1);
        assert!(ws2.revision >= 1);
    }

    #[test]
    fn pages_are_independent_and_undoable() {
        let mut ws = Workspace::demo();
        assert_eq!(ws.dashboard.items.len(), 2);
        ws.apply("human", "graphcraft_add_page", "add page", None, |w| {
            let idx = w.dashboard.add("Details");
            w.dashboard.set_active(idx)
        })
        .unwrap();
        assert_eq!(ws.dashboard.items.len(), 3);
        assert_eq!(ws.dashboard.name, "Details");
        assert!(ws.dashboard.visuals.is_empty());

        ws.apply("human", "graphcraft_add_visual", "add text", None, |w| {
            let id = w.dashboard.new_id();
            w.dashboard.visuals.push(Visual {
                id,
                kind: VisualKind::Text,
                title: "Hello".into(),
                bindings: vec![],
                format: Format::default(),
                x: 10.0,
                y: 10.0,
                w: 300.0,
                h: 100.0,
                note: None,
                filters: vec![],
            });
            Ok(())
        })
        .unwrap();
        assert_eq!(ws.dashboard.visuals.len(), 1);

        ws.dashboard.set_active(0).unwrap();
        assert_eq!(ws.dashboard.visuals.len(), 7);
        ws.dashboard.set_active(2).unwrap();
        assert_eq!(ws.dashboard.visuals.len(), 1);

        ws.undo().unwrap();
        assert_eq!(ws.dashboard.visuals.len(), 0);
        ws.undo().unwrap();
        assert_eq!(ws.dashboard.items.len(), 2);
    }

    #[test]
    fn page_filters_change_every_visual() {
        let mut ws = Workspace::demo();
        let total = |ws: &Workspace| -> f64 {
            ws.view_map()
                .get("v4")
                .and_then(|dv| dv.series.first())
                .map(|s| s.values.iter().filter_map(|v| v.as_f64()).sum())
                .unwrap_or(0.0)
        };
        let before = total(&ws);
        ws.apply("human", "graphcraft_set_page_filter", "filter", None, |w| {
            w.dashboard.filters.push(crate::query::Filter::In {
                field: FieldRef::new("Territory", "Continent"),
                values: vec![crate::value::Value::Text("Europe".into())],
            });
            Ok(())
        })
        .unwrap();
        let after = total(&ws);
        assert!(after < before, "{after} should be smaller than {before}");
        ws.apply("human", "graphcraft_clear_filters", "clear", None, |w| {
            w.dashboard.filters.clear();
            Ok(())
        })
        .unwrap();
        let restored = total(&ws);
        assert!((restored - before).abs() < 1.0);
    }

    #[test]
    fn text_visual_renders_wrapped_lines() {
        let mut ws = Workspace::demo();
        ws.apply("human", "graphcraft_add_visual", "text", None, |w| {
            let id = w.dashboard.new_id();
            w.dashboard.visuals.push(Visual {
                id,
                kind: VisualKind::Text,
                title: "Quarterly review of sales performance across every region".into(),
                bindings: vec![],
                format: Format {
                    show_title: false,
                    title_size: 18.0,
                    ..Default::default()
                },
                x: 20.0,
                y: 20.0,
                w: 240.0,
                h: 160.0,
                note: None,
                filters: vec![],
            });
            Ok(())
        })
        .unwrap();
        let scene = ws.scene(1180.0, 760.0);
        let texts = scene
            .items
            .iter()
            .filter(|i| matches!(i, crate::scene::Item::Text { .. }))
            .count();
        assert!(texts > 3, "expected wrapped text lines, got {texts}");
    }

    #[test]
    fn demo_passes_its_own_geometry_checks() {
        let ws = Workspace::demo();
        let findings = ws.audit();
        assert!(
            !findings.iter().any(|f| f.code == "overlapping-visuals"),
            "{findings:?}"
        );
        assert!(
            !findings.iter().any(|f| f.code == "off-canvas"),
            "{findings:?}"
        );
    }
}
