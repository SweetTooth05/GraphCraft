//! A dashboard: visuals on a canvas, plus the current cross-filter selection.

use crate::dataset::{Dataset, FieldRef};
use crate::query::Filter;
use crate::visual::{Role, Visual, VisualKind};
use serde::{Deserialize, Deserializer, Serialize};
use std::ops::{Deref, DerefMut};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Selection {
    pub source_visual: String,
    pub table: String,
    pub column: String,
    pub values: Vec<String>,
}

impl Selection {
    pub fn field(&self, _ds: &Dataset) -> Option<FieldRef> {
        Some(FieldRef::new(&self.table, &self.column))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dashboard {
    pub name: String,
    pub visuals: Vec<Visual>,
    pub canvas_width: f32,
    pub canvas_height: f32,
    pub theme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selection>,
    #[serde(default)]
    pub next_id: u32,
    /// Page level filters, applied to every visual on the page.
    #[serde(default)]
    pub filters: Vec<Filter>,
    /// Power BI's "Edit interactions": when off, selections do not highlight.
    #[serde(default = "yes")]
    pub cross_filter_enabled: bool,
}

fn yes() -> bool {
    true
}

impl Default for Dashboard {
    fn default() -> Self {
        Self {
            name: "Overview".into(),
            visuals: vec![],
            canvas_width: 1180.0,
            canvas_height: 700.0,
            theme: "powerbi".into(),
            selection: None,
            next_id: 1,
            filters: vec![],
            cross_filter_enabled: true,
        }
    }
}

impl Dashboard {
    pub fn get(&self, id: &str) -> Option<&Visual> {
        self.visuals.iter().find(|v| v.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Visual> {
        self.visuals.iter_mut().find(|v| v.id == id)
    }

    pub fn new_id(&mut self) -> String {
        let id = format!("v{}", self.next_id);
        self.next_id += 1;
        id
    }

    /// First free rectangle in a simple row-major packing of the canvas.
    pub fn free_rect(&self, w: f32, h: f32) -> (f32, f32) {
        let pad = 16.0;
        let cols = (((self.canvas_width - pad) / (w + pad)).floor() as usize).max(1);
        let max_rows = (((self.canvas_height - pad) / (h + pad)).floor() as usize).max(1);
        for row in 0..max_rows {
            for col in 0..cols {
                let x = pad + col as f32 * (w + pad);
                let y = pad + row as f32 * (h + pad);
                if x + w > self.canvas_width - pad && col > 0 {
                    continue;
                }
                let candidate = crate::scene::Rect::new(x, y, w, h);
                let clash = self.visuals.iter().any(|v| {
                    let r = crate::scene::Rect::new(v.x, v.y, v.w, v.h);
                    !(candidate.right() <= r.x
                        || candidate.x >= r.right()
                        || candidate.bottom() <= r.y
                        || candidate.y >= r.bottom())
                });
                if !clash {
                    return (x, y);
                }
            }
        }
        // Full canvas: append a new row below the existing content.
        let bottom = self
            .visuals
            .iter()
            .map(|v| v.y + v.h)
            .fold(0.0f32, f32::max);
        (pad, bottom + pad)
    }

    pub fn validate(&self, ds: &Dataset) -> Vec<String> {
        let mut issues = Vec::new();
        for v in &self.visuals {
            if v.w < 120.0 || v.h < 90.0 {
                issues.push(format!("{} is very small ({}x{})", v.id, v.w, v.h));
            }
            let categories = v.bindings_of(Role::Category).count();
            let values = v.bindings_of(Role::Values).count();
            if values == 0 {
                issues.push(format!("{} has no value field", v.id));
            }
            if v.kind.is_cartesian() || matches!(v.kind, VisualKind::Pie | VisualKind::Donut) {
                if categories == 0 {
                    issues.push(format!("{} needs a category field", v.id));
                }
            }
            for b in &v.bindings {
                if let crate::visual::Bound::Field { field } = &b.bound {
                    if ds.column(field).is_none() {
                        issues.push(format!(
                            "{} references missing field {}",
                            v.id,
                            field.query_ref()
                        ));
                    }
                }
            }
        }
        issues
    }

    pub fn visual_at(&self, x: f32, y: f32) -> Option<&Visual> {
        self.visuals
            .iter()
            .rev()
            .find(|v| x >= v.x && x <= v.x + v.w && y >= v.y && y <= v.y + v.h)
    }

    /// Bring to front for hit-testing and paint order.
    pub fn raise(&mut self, id: &str) {
        if let Some(pos) = self.visuals.iter().position(|v| v.id == id) {
            let v = self.visuals.remove(pos);
            self.visuals.push(v);
        }
    }

    pub fn selection_for(&self, visual: &Visual, category: &str) -> Option<Selection> {
        let field = visual
            .bindings_of(Role::Category)
            .find_map(|b| match &b.bound {
                crate::visual::Bound::Field { field } => Some(field.clone()),
                _ => None,
            })?;
        Some(Selection {
            source_visual: visual.id.clone(),
            table: field.table,
            column: field.column,
            values: vec![category.to_string()],
        })
    }
}

/// Power BI bookmark: a named capture of the report state (page, page and
/// visual filters, selection) that can be re-applied in one click.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bookmark {
    pub name: String,
    pub page: usize,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selection>,
    #[serde(default)]
    pub visual_filters: Vec<(String, Vec<Filter>)>,
}

/// Report pages. Deref keeps `workspace.dashboard` pointing at the active page,
/// so page support does not complicate every call site.
#[derive(Clone, Debug, Serialize)]
pub struct Pages {
    pub items: Vec<Dashboard>,
    pub active: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<Bookmark>,
}

impl Default for Pages {
    fn default() -> Self {
        Self {
            items: vec![Dashboard::default()],
            active: 0,
            bookmarks: vec![],
        }
    }
}

impl<'de> Deserialize<'de> for Pages {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Pages {
                items: Vec<Dashboard>,
                active: usize,
                #[serde(default)]
                bookmarks: Vec<Bookmark>,
            },
            One(Dashboard),
        }
        let repr = Repr::deserialize(deserializer)?;
        let mut pages = match repr {
            Repr::Pages {
                items,
                active,
                bookmarks,
            } => Pages {
                items,
                active,
                bookmarks,
            },
            Repr::One(dashboard) => Pages {
                items: vec![dashboard],
                active: 0,
                bookmarks: vec![],
            },
        };
        if pages.items.is_empty() {
            pages.items.push(Dashboard::default());
        }
        pages.active = pages.active.min(pages.items.len() - 1);
        Ok(pages)
    }
}

impl Deref for Pages {
    type Target = Dashboard;
    fn deref(&self) -> &Dashboard {
        &self.items[self.active.min(self.items.len() - 1)]
    }
}

impl DerefMut for Pages {
    fn deref_mut(&mut self) -> &mut Dashboard {
        let idx = self.active.min(self.items.len() - 1);
        &mut self.items[idx]
    }
}

impl Pages {
    pub fn new(dashboard: Dashboard) -> Self {
        Self {
            items: vec![dashboard],
            active: 0,
            bookmarks: vec![],
        }
    }

    /// Capture the current view as a bookmark (replacing one with the same name).
    pub fn capture_bookmark(&mut self, name: &str) -> usize {
        let page = &self.items[self.active.min(self.items.len() - 1)];
        let b = Bookmark {
            name: name.to_string(),
            page: self.active,
            filters: page.filters.clone(),
            selection: page.selection.clone(),
            visual_filters: page
                .visuals
                .iter()
                .filter(|v| !v.filters.is_empty())
                .map(|v| (v.id.clone(), v.filters.clone()))
                .collect(),
        };
        self.bookmarks.retain(|x| !x.name.eq_ignore_ascii_case(name));
        self.bookmarks.push(b);
        self.bookmarks.len() - 1
    }

    pub fn apply_bookmark(&mut self, name: &str) -> Result<(), String> {
        let b = self
            .bookmarks
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(name))
            .cloned()
            .ok_or_else(|| format!("no bookmark named {name:?}"))?;
        self.set_active(b.page.min(self.items.len() - 1))?;
        let page = &mut self.items[self.active];
        page.filters = b.filters;
        page.selection = b.selection;
        for v in &mut page.visuals {
            v.filters = b
                .visual_filters
                .iter()
                .find(|(id, _)| *id == v.id)
                .map(|(_, f)| f.clone())
                .unwrap_or_default();
        }
        Ok(())
    }

    pub fn add(&mut self, name: &str) -> usize {
        let mut page = Dashboard::default();
        page.name = name.to_string();
        page.theme = self.items[self.active.min(self.items.len() - 1)]
            .theme
            .clone();
        self.items.push(page);
        self.items.len() - 1
    }

    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        if self.items.len() <= 1 {
            return Err("a report needs at least one page".into());
        }
        if index >= self.items.len() {
            return Err(format!("no page at index {index}"));
        }
        self.items.remove(index);
        if self.active >= self.items.len() {
            self.active = self.items.len() - 1;
        }
        Ok(())
    }

    pub fn set_active(&mut self, index: usize) -> Result<(), String> {
        if index >= self.items.len() {
            return Err(format!("no page at index {index}"));
        }
        self.active = index;
        Ok(())
    }

    pub fn names(&self) -> Vec<String> {
        self.items.iter().map(|p| p.name.clone()).collect()
    }
}
