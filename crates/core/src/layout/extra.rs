//! Scene builders for the rest of the Power BI core visual set: table and
//! matrix (with totals and conditional formatting), slicer, waterfall,
//! funnel, gauge, treemap, line-and-column combo and multi-row card.

use super::{
    AXIS_TEXT, category_label, draw_legend, empty_state, fmt_value, has_any_highlight,
    series_color,
};
use crate::query::DataView;
use crate::scale::{
    BandScale, LinearScale, nice_domain, ordinal_tick_indices, recommended_y_ticks, text_width,
    truncate_to_width,
};
use crate::scene::{Anchor, Hit, Item, Point, Rect, Scene};
use crate::theme::Theme;
use crate::value::{Value, format_compact, format_value};
use crate::visual::{Role, Visual};

fn rect(r: Rect, fill: &str, opacity: f32, radius: f32) -> Item {
    Item::Rect {
        rect: r,
        fill: Some(fill.to_string()),
        stroke: None,
        stroke_width: 0.0,
        radius,
        opacity,
    }
}

fn hit(visual: &Visual, r: Rect, category: Option<String>, series: Option<String>, value: Option<f64>) -> Hit {
    Hit {
        rect: r,
        visual_id: visual.id.clone(),
        category,
        series,
        value,
        label: None,
        extra: vec![],
    }
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(|v| v.as_f64()).unwrap_or(0.0)
}

/// Format a value with the format of its own measure column, so a card
/// showing revenue and margin % formats each correctly.
fn fmt_series(visual: &Visual, dv: &DataView, si: usize, v: &Value, compact: bool) -> String {
    if compact {
        if let Value::Number(n) = v {
            return format_compact(*n);
        }
    }
    let fmt = visual.format.value_format.clone().or_else(|| {
        let q = &dv.series.get(si)?.query_ref;
        dv.columns.iter().find(|c| &c.query_ref == q).and_then(|c| c.format.clone())
    });
    format_value(v, fmt.as_deref(), v.type_of())
}

// ---------------------------------------------------------------------------
// Table and matrix
// ---------------------------------------------------------------------------

pub(super) fn grid(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect, matrix: bool) {
    if dv.columns.is_empty() {
        empty_state(scene, theme, body, "Add fields");
        return;
    }
    let ncat = dv.categories.first().map(|r| r.len()).unwrap_or(0);
    let pivoted = matrix && visual.bindings_of(Role::Series).next().is_some();
    let totals = dv.totals.as_ref().filter(|_| visual.format.show_totals);
    let row_totals = pivoted && totals.is_some_and(|t| !t.rows.is_empty());

    // Column headers: categories, value columns, optional row total.
    let mut heads: Vec<String> = dv.columns.iter().take(ncat).map(|c| c.display.clone()).collect();
    heads.extend(dv.series.iter().map(|s| s.name.clone()));
    if row_totals {
        heads.push("Total".into());
    }
    let ncols = heads.len();
    let fmt_for = |ci: usize| -> Option<String> {
        if ci < ncat {
            dv.columns.get(ci).and_then(|c| c.format.clone())
        } else {
            visual.format.value_format.clone().or_else(|| {
                dv.columns.iter().rev().find(|c| c.is_measure).and_then(|c| {
                    if pivoted {
                        c.format.clone()
                    } else {
                        dv.columns.get(ci).and_then(|x| x.format.clone()).or(c.format.clone())
                    }
                })
            })
        }
    };
    let cell = |r: usize, ci: usize| -> Value {
        if ci < ncat {
            dv.categories[r].get(ci).cloned().unwrap_or(Value::Null)
        } else if ci - ncat < dv.series.len() {
            dv.series[ci - ncat].values.get(r).cloned().unwrap_or(Value::Null)
        } else {
            totals.and_then(|t| t.rows.get(r).cloned()).unwrap_or(Value::Null)
        }
    };
    let text_of = |v: &Value, ci: usize| format_value(v, fmt_for(ci).as_deref(), v.type_of());

    let row_h = 22.0;
    let header_h = 26.0;
    let total_h = if totals.is_some() { row_h + 2.0 } else { 0.0 };
    let max_rows = (((body.h - header_h - total_h) / row_h).floor() as usize).max(1);
    let rows = dv.categories.len().min(max_rows);

    let mut widths: Vec<f32> = heads.iter().map(|h| text_width(h, 10.0) + 16.0).collect();
    for r in 0..rows.min(60) {
        for (ci, w) in widths.iter_mut().enumerate() {
            *w = w.max(text_width(&text_of(&cell(r, ci), ci), 10.0) + 16.0);
        }
    }
    if let Some(t) = totals {
        for (si, v) in t.grand.iter().enumerate() {
            if let Some(w) = widths.get_mut(ncat + si) {
                *w = w.max(text_width(&text_of(v, ncat + si), 10.0) + 18.0);
            }
        }
    }
    for w in &mut widths {
        *w = w.min(body.w * 0.5);
    }
    let total_w: f32 = widths.iter().sum();
    if total_w > body.w {
        let k = body.w / total_w;
        widths.iter_mut().for_each(|w| *w *= k);
    } else if ncols > 0 {
        // Stretch to fill, like Power BI's "auto-size width".
        let extra = (body.w - total_w) / ncols as f32;
        widths.iter_mut().for_each(|w| *w += extra);
    }
    let table_w: f32 = widths.iter().sum();
    let xs: Vec<f32> = widths
        .iter()
        .scan(body.x, |x, w| {
            let at = *x;
            *x += w;
            Some(at)
        })
        .collect();

    // Conditional formatting ranges per value column.
    let ranges: Vec<(f64, f64)> = (ncat..ncols)
        .map(|ci| {
            let vals: Vec<f64> = (0..rows).filter_map(|r| cell(r, ci).as_f64()).collect();
            let lo = vals.iter().cloned().fold(f64::INFINITY, f64::min);
            let hi = vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            (lo, hi)
        })
        .collect();

    scene.push(rect(Rect::new(body.x, body.y, table_w, header_h), &theme.background, 1.0, 0.0));
    for (ci, h) in heads.iter().enumerate() {
        let numeric = ci >= ncat;
        let (tx, anchor) = if numeric { (xs[ci] + widths[ci] - 8.0, Anchor::End) } else { (xs[ci] + 8.0, Anchor::Start) };
        scene.push(Item::text_bold(tx, body.y + header_h / 2.0, truncate_to_width(h, 10.0, widths[ci] - 12.0), 10.0, &theme.text, anchor));
    }
    scene.push(Item::line(
        vec![Point::new(body.x, body.y + header_h), Point::new(body.x + table_w, body.y + header_h)],
        theme.axis.clone(),
        1.0,
    ));

    let has_sel = has_any_highlight(dv);
    for r in 0..rows {
        let y = body.y + header_h + r as f32 * row_h;
        let dim = if has_sel && !dv.series.iter().any(|s| s.highlights.get(r).copied().flatten().is_some()) {
            0.35
        } else {
            1.0
        };
        if r % 2 == 1 {
            scene.push(rect(Rect::new(body.x, y, table_w, row_h), &theme.background, 0.6, 0.0));
        }
        for ci in 0..ncols {
            let v = cell(r, ci);
            let numeric = ci >= ncat;
            if numeric {
                if let (Some(x), (lo, hi)) = (v.as_f64(), ranges[ci - ncat]) {
                    if visual.format.color_scale && hi > lo {
                        let t = ((x - lo) / (hi - lo)) as f32;
                        scene.push(rect(Rect::new(xs[ci] + 1.0, y + 1.0, widths[ci] - 2.0, row_h - 2.0), &theme.accent, 0.06 + 0.5 * t, 0.0));
                    }
                    if visual.format.data_bars && hi > 0.0 {
                        let frac = (x.max(0.0) / hi) as f32;
                        scene.push(rect(Rect::new(xs[ci] + 4.0, y + 4.0, (widths[ci] - 8.0) * frac, row_h - 8.0), &theme.accent, 0.28, 1.5));
                    }
                }
            }
            let text = truncate_to_width(&text_of(&v, ci), 10.0, widths[ci] - 12.0);
            let (tx, anchor) = if numeric { (xs[ci] + widths[ci] - 8.0, Anchor::End) } else { (xs[ci] + 8.0, Anchor::Start) };
            let mut item = if numeric && ci == ncols - 1 && row_totals {
                Item::text_bold(tx, y + row_h / 2.0, text, 10.0, &theme.text, anchor)
            } else {
                Item::text(tx, y + row_h / 2.0, text, 10.0, &theme.text, anchor)
            };
            if let Item::Text { opacity, .. } = &mut item {
                *opacity = dim;
            }
            scene.push(item);
        }
        scene.hits.push(hit(visual, Rect::new(body.x, y, table_w, row_h), Some(category_label(dv, r, 0)), None, None));
    }

    let mut y = body.y + header_h + rows as f32 * row_h;
    if let Some(t) = totals {
        scene.push(Item::line(vec![Point::new(body.x, y), Point::new(body.x + table_w, y)], theme.text.clone(), 1.0));
        scene.push(rect(Rect::new(body.x, y + 1.0, table_w, row_h), &theme.background, 1.0, 0.0));
        scene.push(Item::text_bold(xs[0] + 8.0, y + 1.0 + row_h / 2.0, "Total", 10.0, &theme.text, Anchor::Start));
        let mut cells: Vec<Value> = t.grand.clone();
        if row_totals {
            cells.push(t.corner.clone().unwrap_or(Value::Null));
        }
        for (k, v) in cells.iter().enumerate() {
            let ci = ncat + k;
            if ci >= ncols || (ci == 0 && ncat == 0) {
                continue; // the "Total" label occupies the first column
            }
            scene.push(Item::text_bold(
                xs[ci] + widths[ci] - 8.0,
                y + 1.0 + row_h / 2.0,
                truncate_to_width(&text_of(v, ci), 10.0, widths[ci] - 12.0),
                10.0,
                &theme.text,
                Anchor::End,
            ));
        }
        y += row_h + 2.0;
    }
    if dv.categories.len() > rows {
        scene.push(Item::text(body.x, (y + 9.0).min(body.bottom() - 2.0), format!("{rows} of {} rows", dv.categories.len()), 9.0, &theme.muted, Anchor::Start));
    }
}

// ---------------------------------------------------------------------------
// Slicer
// ---------------------------------------------------------------------------

pub(super) fn slicer(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    if dv.categories.is_empty() {
        empty_state(scene, theme, body, "Add a field to slice by");
        return;
    }
    let selected = &visual.format.slicer_values;
    let row_h = 24.0;
    let max_rows = ((body.h / row_h).floor() as usize).max(1);
    let n = dv.categories.len();
    let shown = if n > max_rows { max_rows - 1 } else { n };
    for i in 0..shown {
        let label = category_label(dv, i, 0);
        let raw = dv.categories[i].first().map(|v| v.as_text()).unwrap_or_default();
        let on = selected.iter().any(|s| s.eq_ignore_ascii_case(&raw) || s.eq_ignore_ascii_case(&label));
        let y = body.y + i as f32 * row_h;
        let cy = y + row_h / 2.0;
        let bx = body.x + 2.0;
        scene.push(Item::Rect {
            rect: Rect::new(bx, cy - 6.5, 13.0, 13.0),
            fill: Some(if on { theme.accent.clone() } else { theme.surface.clone() }),
            stroke: Some(if on { theme.accent.clone() } else { theme.axis.clone() }),
            stroke_width: 1.0,
            radius: 2.0,
            opacity: 1.0,
        });
        if on {
            scene.push(Item::line(vec![Point::new(bx + 3.0, cy), Point::new(bx + 5.5, cy + 3.0), Point::new(bx + 10.0, cy - 3.5)], "#FFFFFF", 1.6));
        }
        let label = if label.is_empty() { "(Blank)".to_string() } else { label };
        scene.push(Item::text(bx + 21.0, cy, truncate_to_width(&label, 11.0, body.w - 26.0), 11.0, &theme.text, Anchor::Start));
        let mut h = hit(visual, Rect::new(body.x, y, body.w, row_h), Some(raw), None, None);
        h.label = Some("slicer".into());
        scene.hits.push(h);
    }
    if n > shown {
        scene.push(Item::text(body.x + 2.0, body.y + shown as f32 * row_h + row_h / 2.0, format!("+{} more", n - shown), 10.0, &theme.muted, Anchor::Start));
    }
}

// ---------------------------------------------------------------------------
// Value axis helper shared by waterfall and combo
// ---------------------------------------------------------------------------

struct Axis {
    scale: LinearScale,
    ticks: Vec<f64>,
}

fn value_axis(lo: f64, hi: f64, top: f32, bottom: f32) -> Axis {
    let count = recommended_y_ticks(bottom - top);
    let (lo, hi) = nice_domain(lo.min(0.0), hi.max(lo + 1e-9), count, true);
    let scale = LinearScale::new((lo, hi), (bottom, top));
    let ticks = scale.ticks(count);
    Axis { scale, ticks }
}

fn axis_width(visual: &Visual, dv: &DataView, axis: &Axis) -> f32 {
    axis.ticks
        .iter()
        .map(|t| text_width(&fmt_value(visual, dv, &Value::Number(*t), true), AXIS_TEXT))
        .fold(20.0, f32::max)
        + 8.0
}

fn draw_category_labels(scene: &mut Scene, dv: &DataView, theme: &Theme, band: &BandScale, labels: &[String], y: f32) {
    let max_ticks = ((band.step() * labels.len() as f32) / 60.0).max(1.0) as usize;
    for i in ordinal_tick_indices(labels.len(), max_ticks.max(1)) {
        scene.push(Item::text(band.center(i), y, truncate_to_width(&labels[i], AXIS_TEXT, band.step() * 1.6), AXIS_TEXT, &theme.muted, Anchor::Middle));
    }
    let _ = dv;
}

// ---------------------------------------------------------------------------
// Waterfall
// ---------------------------------------------------------------------------

pub(super) fn waterfall(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    let Some(series) = dv.series.first() else {
        empty_state(scene, theme, body, "Add a category and a value");
        return;
    };
    let n = dv.categories.len();
    if n == 0 {
        empty_state(scene, theme, body, "No data");
        return;
    }
    let deltas: Vec<f64> = (0..n).map(|i| num(series.values.get(i))).collect();
    let mut steps = Vec::with_capacity(n + 1);
    let mut cum = 0.0;
    for d in &deltas {
        steps.push((cum, cum + d));
        cum += d;
    }
    steps.push((0.0, cum));
    let lo = steps.iter().map(|(a, b)| a.min(*b)).fold(0.0, f64::min);
    let hi = steps.iter().map(|(a, b)| a.max(*b)).fold(0.0, f64::max);
    let label_h = 18.0;
    let axis = value_axis(lo, hi, body.y + 4.0, body.bottom() - label_h);
    let left = axis_width(visual, dv, &axis);
    let inner = Rect::new(body.x + left, body.y + 4.0, body.w - left, body.h - label_h - 4.0);
    for t in &axis.ticks {
        let y = axis.scale.map(*t);
        if visual.format.gridlines {
            scene.push(Item::line(vec![Point::new(inner.x, y), Point::new(inner.right(), y)], theme.grid.clone(), 1.0));
        }
        scene.push(Item::text(inner.x - 6.0, y, fmt_value(visual, dv, &Value::Number(*t), true), AXIS_TEXT, &theme.muted, Anchor::End));
    }
    let band = BandScale::new(n + 1, inner.x, inner.right(), 0.25, 0.1);
    let mut labels: Vec<String> = (0..n).map(|i| category_label(dv, i, 0)).collect();
    labels.push("Total".into());
    for (i, (a, b)) in steps.iter().enumerate() {
        let (y0, y1) = (axis.scale.map(*a), axis.scale.map(*b));
        let top = y0.min(y1);
        let h = (y0 - y1).abs().max(1.0);
        let is_total = i == n;
        let color = if is_total {
            theme.accent.clone()
        } else if b >= a {
            theme.good.clone()
        } else {
            theme.bad.clone()
        };
        let r = Rect::new(band.band_start(i), top, band.bandwidth(), h);
        scene.push(rect(r, &color, 1.0, 1.0));
        if i < n {
            // Connector to the next step.
            let next_x = band.band_start(i + 1);
            scene.push(Item::Line { points: vec![Point::new(r.right(), y1), Point::new(next_x, y1)], stroke: theme.axis.clone(), width: 1.0, dash: Some((2.0, 2.0)), opacity: 1.0 });
        }
        if visual.format.data_labels {
            let v = if is_total { *b } else { b - a };
            scene.push(Item::text(r.center().x, top - 7.0, format_compact(v), 9.0, &theme.muted, Anchor::Middle));
        }
        scene.hits.push(hit(visual, r, Some(labels[i].clone()), Some(series.name.clone()), Some(if is_total { *b } else { b - a })));
    }
    draw_category_labels(scene, dv, theme, &band, &labels, inner.bottom() + label_h / 2.0 + 2.0);
}

// ---------------------------------------------------------------------------
// Funnel
// ---------------------------------------------------------------------------

pub(super) fn funnel(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    let Some(series) = dv.series.first() else {
        empty_state(scene, theme, body, "Add a category and a value");
        return;
    };
    let n = dv.categories.len();
    if n == 0 {
        empty_state(scene, theme, body, "No data");
        return;
    }
    let vals: Vec<f64> = (0..n).map(|i| num(series.values.get(i)).max(0.0)).collect();
    let max = vals.iter().cloned().fold(0.0, f64::max).max(1e-9);
    let first = vals.first().copied().unwrap_or(0.0).max(1e-9);
    let labels: Vec<String> = (0..n).map(|i| category_label(dv, i, 0)).collect();
    let label_w = labels.iter().map(|l| text_width(l, 10.0)).fold(0.0, f32::max).min(body.w * 0.32) + 10.0;
    let footer = 16.0;
    let gap = 4.0;
    let bar_h = ((body.h - footer - gap * (n as f32 - 1.0)) / n as f32).clamp(8.0, 40.0);
    let area_x = body.x + label_w;
    let area_w = body.w - label_w;
    let color = series_color(visual, theme, 0);
    let has_sel = has_any_highlight(dv);
    for i in 0..n {
        let y = body.y + i as f32 * (bar_h + gap);
        let w = (vals[i] / max) as f32 * area_w;
        let x = area_x + (area_w - w) / 2.0;
        let r = Rect::new(x, y, w.max(1.0), bar_h);
        let hl = series.highlights.get(i).copied().flatten();
        scene.push(rect(r, &color, if has_sel && hl.is_none() { 0.3 } else { 1.0 }, 1.0));
        scene.push(Item::text(body.x, y + bar_h / 2.0, truncate_to_width(&labels[i], 10.0, label_w - 8.0), 10.0, &theme.text, Anchor::Start));
        let txt = format!("{}  {:.0}%", fmt_value(visual, dv, &Value::Number(vals[i]), true), vals[i] / first * 100.0);
        let inside = text_width(&txt, 9.5) + 8.0 < w;
        scene.push(Item::text(
            area_x + area_w / 2.0,
            y + bar_h / 2.0,
            txt,
            9.5,
            if inside { "#FFFFFF" } else { theme.text.as_str() },
            Anchor::Middle,
        ));
        scene.hits.push(hit(visual, r, Some(labels[i].clone()), Some(series.name.clone()), Some(vals[i])));
    }
    let last = vals.last().copied().unwrap_or(0.0);
    scene.push(Item::text(area_x + area_w / 2.0, body.bottom() - 6.0, format!("Conversion {:.1}%", last / first * 100.0), 9.5, &theme.muted, Anchor::Middle));
}

// ---------------------------------------------------------------------------
// Gauge
// ---------------------------------------------------------------------------

pub(super) fn gauge(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    let Some(series) = dv.series.first() else {
        empty_state(scene, theme, body, "Add a value");
        return;
    };
    let value = num(series.values.first());
    let target = dv.series.get(1).and_then(|s| s.values.first()).and_then(|v| v.as_f64());
    let min = visual.format.value_min.unwrap_or(0.0);
    let max = visual.format.value_max.unwrap_or_else(|| {
        let base = target.map(|t| t.max(value) * 1.2).unwrap_or(value * 2.0);
        let (_, hi) = nice_domain(min, base.max(min + 1.0), 5, true);
        hi
    });
    let span = (max - min).max(1e-9);
    let frac = ((value - min) / span).clamp(0.0, 1.0) as f32;
    let cx = body.center().x;
    let r = (body.w / 2.0 - 8.0).min(body.h - 34.0).max(20.0);
    let cy = body.y + 6.0 + r;
    let inner = r * 0.62;
    scene.push(Item::Arc { cx, cy, r, inner_r: inner, start_deg: 180.0, end_deg: 360.0, fill: theme.grid.clone(), opacity: 1.0 });
    if frac > 0.0 {
        scene.push(Item::Arc { cx, cy, r, inner_r: inner, start_deg: 180.0, end_deg: 180.0 + 180.0 * frac, fill: series_color(visual, theme, 0), opacity: 1.0 });
    }
    if let Some(t) = target {
        let a = (180.0 + 180.0 * ((t - min) / span).clamp(0.0, 1.0) as f32).to_radians();
        scene.push(Item::line(
            vec![Point::new(cx + (inner - 4.0) * a.cos(), cy + (inner - 4.0) * a.sin()), Point::new(cx + (r + 4.0) * a.cos(), cy + (r + 4.0) * a.sin())],
            theme.text.clone(),
            2.0,
        ));
    }
    let size = (r * 0.22).clamp(12.0, 26.0);
    let mut text = fmt_series(visual, dv, 0, &Value::Number(value), false);
    if text_width(&text, size) > inner * 1.7 {
        let unit = fmt_series(visual, dv, 0, &Value::Number(0.0), false);
        let prefix: String = unit.chars().take_while(|c| !c.is_ascii_digit() && *c != '-').collect();
        text = format!("{prefix}{}", format_compact(value));
    }
    scene.push(Item::text_bold(cx, cy - inner * 0.3, text.clone(), size, &theme.text, Anchor::Middle));
    scene.push(Item::text(cx - (r + inner) / 2.0, cy + 10.0, fmt_series(visual, dv, 0, &Value::Number(min), true), 9.5, &theme.muted, Anchor::Middle));
    scene.push(Item::text(cx + (r + inner) / 2.0, cy + 10.0, fmt_series(visual, dv, 0, &Value::Number(max), true), 9.5, &theme.muted, Anchor::Middle));
    if let (Some(t), Some(s)) = (target, dv.series.get(1)) {
        scene.push(Item::text(cx, cy + 12.0, format!("{} {}", s.name, fmt_series(visual, dv, 1, &Value::Number(t), true)), 9.5, &theme.muted, Anchor::Middle));
    }
    let mut h = hit(visual, Rect::new(cx - r, cy - r, 2.0 * r, r), None, Some(series.name.clone()), Some(value));
    h.label = Some(text);
    scene.hits.push(h);
}

// ---------------------------------------------------------------------------
// Treemap (squarified, Bruls et al.)
// ---------------------------------------------------------------------------

fn worst(row: &[f64], side: f64) -> f64 {
    let s: f64 = row.iter().sum();
    let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
    for &a in row {
        lo = lo.min(a);
        hi = hi.max(a);
    }
    let (s2, w2) = (s * s, side * side);
    (w2 * hi / s2).max(s2 / (w2 * lo))
}

pub fn squarify(values: &[f64], area: Rect) -> Vec<Rect> {
    let total: f64 = values.iter().sum();
    let mut out = vec![Rect::default(); values.len()];
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return out;
    }
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|a, b| values[*b].partial_cmp(&values[*a]).unwrap_or(std::cmp::Ordering::Equal));
    let scale = (area.w as f64 * area.h as f64) / total;
    let areas: Vec<f64> = order.iter().map(|&i| values[i] * scale).collect();
    let (mut x, mut y, mut w, mut h) = (area.x as f64, area.y as f64, area.w as f64, area.h as f64);
    let mut i = 0;
    while i < areas.len() {
        let side = w.min(h);
        let mut j = i + 1;
        while j < areas.len() && areas[j] > 0.0 && worst(&areas[i..=j], side) <= worst(&areas[i..j], side) {
            j += 1;
        }
        let row = &areas[i..j];
        let s: f64 = row.iter().sum();
        if w >= h {
            let cw = if h > 0.0 { s / h } else { 0.0 };
            let mut yy = y;
            for (k, a) in row.iter().enumerate() {
                let ch = if cw > 0.0 { a / cw } else { 0.0 };
                out[order[i + k]] = Rect::new(x as f32, yy as f32, cw as f32, ch as f32);
                yy += ch;
            }
            x += cw;
            w -= cw;
        } else {
            let rh = if w > 0.0 { s / w } else { 0.0 };
            let mut xx = x;
            for (k, a) in row.iter().enumerate() {
                let cw = if rh > 0.0 { a / rh } else { 0.0 };
                out[order[i + k]] = Rect::new(xx as f32, y as f32, cw as f32, rh as f32);
                xx += cw;
            }
            y += rh;
            h -= rh;
        }
        i = j;
    }
    out
}

pub(super) fn treemap(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    let Some(series) = dv.series.first() else {
        empty_state(scene, theme, body, "Add a category and a value");
        return;
    };
    let n = dv.categories.len();
    let vals: Vec<f64> = (0..n).map(|i| num(series.values.get(i)).max(0.0)).collect();
    if vals.iter().sum::<f64>() <= 0.0 {
        empty_state(scene, theme, body, "No positive values");
        return;
    }
    let rects = squarify(&vals, body);
    let has_sel = has_any_highlight(dv);
    for (i, r) in rects.iter().enumerate() {
        if r.w < 0.5 || r.h < 0.5 {
            continue;
        }
        let cell = r.shrink(1.0);
        let hl = series.highlights.get(i).copied().flatten();
        scene.push(rect(cell, &series_color(visual, theme, i), if has_sel && hl.is_none() { 0.3 } else { 1.0 }, 0.0));
        let label = category_label(dv, i, 0);
        if cell.w > 34.0 && cell.h > 18.0 {
            scene.push(Item::text(cell.x + 6.0, cell.y + 10.0, truncate_to_width(&label, 10.0, cell.w - 10.0), 10.0, "#FFFFFF", Anchor::Start));
            if cell.h > 34.0 {
                scene.push(Item::text_bold(cell.x + 6.0, cell.y + 25.0, truncate_to_width(&fmt_value(visual, dv, &Value::Number(vals[i]), true), 11.0, cell.w - 10.0), 11.0, "#FFFFFF", Anchor::Start));
            }
        }
        scene.hits.push(hit(visual, *r, Some(label), Some(series.name.clone()), Some(vals[i])));
    }
}

// ---------------------------------------------------------------------------
// Line and clustered column
// ---------------------------------------------------------------------------

pub(super) fn combo(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    if dv.series.is_empty() || dv.categories.is_empty() {
        empty_state(scene, theme, body, "Add a category, a column value and a line value");
        return;
    }
    let n = dv.categories.len();
    let names: Vec<String> = dv.series.iter().map(|s| s.name.clone()).collect();
    let colors: Vec<String> = (0..names.len()).map(|i| series_color(visual, theme, i)).collect();
    let legend_h = if visual.format.legend != crate::visual::LegendPosition::None && names.len() > 1 { 20.0 } else { 0.0 };
    if legend_h > 0.0 {
        draw_legend(scene, &names, &colors, theme, Rect::new(body.x, body.y, body.w, legend_h), AXIS_TEXT);
    }
    let label_h = 18.0;
    let top = body.y + legend_h + 4.0;
    let bottom = body.bottom() - label_h;
    let col = &dv.series[0];
    let col_vals: Vec<f64> = (0..n).map(|i| num(col.values.get(i))).collect();
    let line_vals: Vec<f64> = dv.series[1..].iter().flat_map(|s| (0..n).map(move |i| num(s.values.get(i)))).collect();
    let left = value_axis(col_vals.iter().cloned().fold(0.0, f64::min), col_vals.iter().cloned().fold(0.0, f64::max), top, bottom);
    let right = (!line_vals.is_empty()).then(|| {
        value_axis(line_vals.iter().cloned().fold(0.0, f64::min), line_vals.iter().cloned().fold(0.0, f64::max), top, bottom)
    });
    let lw = axis_width(visual, dv, &left);
    let rw = right.as_ref().map(|r| axis_width(visual, dv, r)).unwrap_or(0.0);
    let inner = Rect::new(body.x + lw, top, body.w - lw - rw, bottom - top);
    for t in &left.ticks {
        let y = left.scale.map(*t);
        if visual.format.gridlines {
            scene.push(Item::line(vec![Point::new(inner.x, y), Point::new(inner.right(), y)], theme.grid.clone(), 1.0));
        }
        scene.push(Item::text(inner.x - 6.0, y, fmt_value(visual, dv, &Value::Number(*t), true), AXIS_TEXT, &theme.muted, Anchor::End));
    }
    if let Some(r) = &right {
        let percent = dv
            .columns
            .iter()
            .find(|c| c.query_ref == dv.series[1].query_ref)
            .and_then(|c| c.format.as_deref())
            .is_some_and(|f| f.contains('%'));
        for t in &r.ticks {
            let label = fmt_series(visual, dv, 1, &Value::Number(*t), !percent);
            scene.push(Item::text(inner.right() + 6.0, r.scale.map(*t), label, AXIS_TEXT, &theme.muted, Anchor::Start));
        }
    }
    let band = BandScale::new(n, inner.x, inner.right(), 0.3, 0.15);
    let has_sel = has_any_highlight(dv);
    let zero = left.scale.map(0.0);
    for i in 0..n {
        let y = left.scale.map(col_vals[i]);
        let r = Rect::new(band.band_start(i), y.min(zero), band.bandwidth(), (zero - y).abs().max(0.5));
        let hl = col.highlights.get(i).copied().flatten();
        scene.push(rect(r, &colors[0], if has_sel && hl.is_none() { 0.3 } else { 1.0 }, 1.0));
        scene.hits.push(hit(visual, r, Some(category_label(dv, i, 0)), Some(col.name.clone()), Some(col_vals[i])));
    }
    if let Some(r) = &right {
        for (k, s) in dv.series.iter().enumerate().skip(1) {
            let pts: Vec<Point> = (0..n).map(|i| Point::new(band.center(i), r.scale.map(num(s.values.get(i))))).collect();
            scene.push(Item::line(pts.clone(), colors[k].clone(), 2.0));
            for (i, p) in pts.iter().enumerate() {
                scene.push(Item::circle(p.x, p.y, 3.0, colors[k].clone()));
                scene.hits.push(hit(visual, Rect::new(p.x - 5.0, p.y - 5.0, 10.0, 10.0), Some(category_label(dv, i, 0)), Some(s.name.clone()), s.values.get(i).and_then(|v| v.as_f64())));
            }
        }
    }
    let labels: Vec<String> = (0..n).map(|i| category_label(dv, i, 0)).collect();
    draw_category_labels(scene, dv, theme, &band, &labels, inner.bottom() + label_h / 2.0 + 2.0);
}

// ---------------------------------------------------------------------------
// Multi-row card
// ---------------------------------------------------------------------------

pub(super) fn multi_row_card(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    if dv.series.is_empty() {
        empty_state(scene, theme, body, "Add measures");
        return;
    }
    let grouped = dv.categories.first().is_some_and(|c| !c.is_empty());
    let rows = if grouped { dv.categories.len() } else { 1 };
    let row_h = if grouped { 58.0 } else { body.h.min(80.0) };
    let max_rows = ((body.h / row_h).floor() as usize).max(1);
    let cols = dv.series.len();
    for r in 0..rows.min(max_rows) {
        let y = body.y + r as f32 * row_h;
        scene.push(rect(Rect::new(body.x, y + 4.0, 3.0, row_h - 10.0), &theme.accent, 1.0, 1.5));
        let mut vy = y + row_h * 0.45;
        if grouped {
            scene.push(Item::text_bold(body.x + 12.0, y + 13.0, truncate_to_width(&category_label(dv, r, 0), 11.0, body.w - 16.0), 11.0, &theme.text, Anchor::Start));
            vy = y + 34.0;
        }
        let cw = (body.w - 12.0) / cols as f32;
        for (k, s) in dv.series.iter().enumerate() {
            let x = body.x + 12.0 + k as f32 * cw;
            let v = s.values.get(r).cloned().unwrap_or(Value::Null);
            scene.push(Item::text_bold(x, vy, truncate_to_width(&fmt_series(visual, dv, k, &v, false), 15.0, cw - 6.0), if grouped { 14.0 } else { 18.0 }, &theme.text, Anchor::Start));
            scene.push(Item::text(x, vy + if grouped { 14.0 } else { 18.0 }, truncate_to_width(&s.name, 9.5, cw - 6.0), 9.5, &theme.muted, Anchor::Start));
        }
        if r + 1 < rows.min(max_rows) {
            scene.push(Item::line(vec![Point::new(body.x, y + row_h - 1.0), Point::new(body.right(), y + row_h - 1.0)], theme.grid.clone(), 1.0));
        }
        scene.hits.push(hit(visual, Rect::new(body.x, y, body.w, row_h), grouped.then(|| category_label(dv, r, 0)), None, None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squarify_fills_the_area_without_overlap() {
        let area = Rect::new(0.0, 0.0, 600.0, 400.0);
        let vals = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0];
        let rects = squarify(&vals, area);
        let total: f32 = rects.iter().map(|r| r.w * r.h).sum();
        assert!((total - 240_000.0).abs() < 1.0, "{total}");
        for (i, a) in rects.iter().enumerate() {
            assert!(a.x >= -0.01 && a.right() <= 600.01 && a.y >= -0.01 && a.bottom() <= 400.01);
            for b in rects.iter().skip(i + 1) {
                let ow = (a.right().min(b.right()) - a.x.max(b.x)).max(0.0);
                let oh = (a.bottom().min(b.bottom()) - a.y.max(b.y)).max(0.0);
                assert!(ow * oh < 0.5, "overlap {a:?} {b:?}");
            }
        }
        // Areas are proportional to values.
        assert!((rects[0].w * rects[0].h / 240_000.0 - 6.0 / 24.0).abs() < 1e-3);
    }
}
