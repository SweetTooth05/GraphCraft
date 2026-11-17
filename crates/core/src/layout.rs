//! Scene builders for every visual kind.
//!
//! Layout follows Power BI's chart utilities closely: label spacing comes from
//! measured text, quantitative axes use d3 style nice ticks, ordinal axes drop
//! labels instead of rotating them, and `TickLabelPadding` / axis tick size are
//! the same constants used by `powerbi-visuals-utils-chartutils`.

use crate::query::DataView;
use crate::scale::{
    BandScale, LinearScale, nice_domain, ordinal_tick_indices, recommended_x_ticks,
    recommended_y_ticks, text_width, truncate_to_width,
};
use crate::scene::{Anchor, Hit, Item, Point, Rect, Scene};
use crate::theme::Theme;
use crate::value::{DataType, Value, format_compact, format_date, format_value};
use crate::visual::{LabelPosition, LegendPosition, Visual, VisualKind};

const PAD: f32 = 16.0;
const TITLE_H: f32 = 30.0;
const AXIS_TEXT: f32 = 10.0;
const LABEL_TEXT: f32 = 10.0;
const TICK_SIZE: f32 = 5.0;
const LEGEND_ROW: f32 = 18.0;
const SWATCH: f32 = 9.0;
const MIN_LEFT: f32 = 26.0;
const MAX_LEFT: f32 = 96.0;

pub fn build_visual(visual: &Visual, dv: &DataView, theme: &Theme, w: f32, h: f32) -> Scene {
    let bg = if visual.format.show_background {
        visual
            .format
            .background
            .clone()
            .unwrap_or_else(|| theme.surface.clone())
    } else {
        "none".into()
    };
    let mut scene = Scene::new(w, h, bg);
    scene.text_color = theme.text.clone();
    scene.muted_color = theme.muted.clone();

    let title_h = if visual.kind != VisualKind::Text
        && visual.format.show_title
        && !visual.title.is_empty()
    {
        TITLE_H
    } else {
        0.0
    };
    let body = Rect::new(
        PAD,
        PAD + title_h,
        (w - PAD * 2.0).max(10.0),
        (h - title_h - PAD * 2.0).max(10.0),
    );

    if title_h > 0.0 {
        let title = visual
            .format
            .title
            .clone()
            .unwrap_or_else(|| visual.title.clone());
        scene.push(Item::text_bold(
            PAD,
            PAD + title_h / 2.0 - 2.0,
            truncate_to_width(&title, visual.format.title_size, body.w),
            visual.format.title_size,
            &theme.text,
            Anchor::Start,
        ));
    }

    match visual.kind {
        VisualKind::Column => cartesian(&mut scene, visual, dv, theme, body, false, false),
        VisualKind::Bar => cartesian(&mut scene, visual, dv, theme, body, true, false),
        VisualKind::Line => cartesian(&mut scene, visual, dv, theme, body, false, true),
        VisualKind::Area => cartesian(&mut scene, visual, dv, theme, body, false, true),
        VisualKind::Scatter => scatter(&mut scene, visual, dv, theme, body),
        VisualKind::Pie => pie(&mut scene, visual, dv, theme, body, false),
        VisualKind::Donut => pie(&mut scene, visual, dv, theme, body, true),
        VisualKind::Table => table(&mut scene, visual, dv, theme, body),
        VisualKind::Kpi => kpi(&mut scene, visual, dv, theme, body, true),
        VisualKind::Card => kpi(&mut scene, visual, dv, theme, body, false),
        VisualKind::Text => text_box(&mut scene, visual, theme, body),
    }
    scene
}

fn series_color(visual: &Visual, theme: &Theme, i: usize) -> String {
    if let Some(c) = visual.format.colors.get(i) {
        return c.clone();
    }
    let name = visual
        .format
        .palette
        .clone()
        .unwrap_or_else(|| theme.name.clone());
    let pal = crate::theme::palette(&name);
    if pal.is_empty() {
        theme.color(i)
    } else {
        pal[i % pal.len()].clone()
    }
}

fn is_others(series_name: &str) -> bool {
    series_name.eq_ignore_ascii_case("others")
}

fn category_label(dv: &DataView, row: usize, col: usize) -> String {
    let v = dv.categories.get(row).and_then(|r| r.get(col));
    match v {
        Some(Value::Date(ms)) => format_date(*ms, "MMM d, yyyy"),
        Some(v) => v.as_text(),
        None => String::new(),
    }
}

fn value_format(visual: &Visual, dv: &DataView) -> Option<String> {
    visual.format.value_format.clone().or_else(|| {
        dv.columns
            .iter()
            .rev()
            .find(|c| c.is_measure)
            .and_then(|c| c.format.clone())
    })
}

fn fmt_value(visual: &Visual, dv: &DataView, v: &Value, compact: bool) -> String {
    if compact {
        if let Value::Number(n) = v {
            return format_compact(*n);
        }
    }
    format_value(v, value_format(visual, dv).as_deref(), v.type_of())
}

fn fmt_tick(visual: &Visual, dv: &DataView, v: f64, compact: bool) -> String {
    let val = Value::Number(v);
    let mut s = fmt_value(visual, dv, &val, compact);
    if visual.format.label_precision > 0 && !s.contains('%') {
        s = format!("{v:.*}", visual.format.label_precision);
    }
    s
}

fn dim(has_selection: bool, has_highlight: bool) -> f32 {
    if has_selection && !has_highlight {
        0.32
    } else {
        1.0
    }
}

fn has_any_highlight(dv: &DataView) -> bool {
    dv.series
        .iter()
        .any(|s| s.highlights.iter().any(|h| h.is_some()))
}

// ---------------------------------------------------------------------------
// Cartesian charts
// ---------------------------------------------------------------------------

fn cartesian(
    scene: &mut Scene,
    visual: &Visual,
    dv: &DataView,
    theme: &Theme,
    body: Rect,
    horizontal: bool,
    line_like: bool,
) {
    if dv.series.is_empty() && dv.kind == "categorical" {
        empty_state(scene, theme, body, "Add a value field");
        return;
    }
    let names: Vec<String> = dv.series.iter().map(|s| s.name.clone()).collect();
    let colors: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            if is_others(n) {
                theme.muted.clone()
            } else {
                series_color(visual, theme, i)
            }
        })
        .collect();
    let show_legend = names.len() > 1 && visual.format.legend != LegendPosition::None;

    // Reserve legend space first.
    let mut plot = body;
    if show_legend {
        match visual.format.legend {
            LegendPosition::Top | LegendPosition::Bottom => {
                let rows = legend_rows(&names, body.w, AXIS_TEXT);
                let h = rows as f32 * LEGEND_ROW;
                if visual.format.legend == LegendPosition::Top {
                    draw_legend(
                        scene,
                        &names,
                        &colors,
                        theme,
                        Rect::new(body.x, body.y, body.w, h),
                        AXIS_TEXT,
                    );
                    plot.y += h + 4.0;
                    plot.h -= h + 4.0;
                } else {
                    draw_legend(
                        scene,
                        &names,
                        &colors,
                        theme,
                        Rect::new(body.x, body.bottom() - h, body.w, h),
                        AXIS_TEXT,
                    );
                    plot.h -= h + 4.0;
                }
            }
            LegendPosition::Right => {
                let lw = 104.0_f32.min(body.w * 0.34);
                draw_legend(
                    scene,
                    &names,
                    &colors,
                    theme,
                    Rect::new(body.right() - lw, body.y, lw, body.h),
                    AXIS_TEXT,
                );
                plot.w -= lw + 8.0;
            }
            LegendPosition::Left => {
                let lw = 104.0_f32.min(body.w * 0.34);
                draw_legend(
                    scene,
                    &names,
                    &colors,
                    theme,
                    Rect::new(body.x, body.y, lw, body.h),
                    AXIS_TEXT,
                );
                plot.x += lw + 8.0;
                plot.w -= lw + 8.0;
            }
            LegendPosition::None => {}
        }
    }
    if plot.w < 40.0 || plot.h < 30.0 {
        return;
    }

    let n = dv.categories.len();
    let time_axis = !horizontal
        && dv
            .columns
            .first()
            .map(|c| matches!(c.dtype, Some(DataType::Date) | Some(DataType::DateTime)))
            .unwrap_or(false)
        && dv
            .categories
            .iter()
            .all(|r| matches!(r.first(), Some(Value::Date(_))));

    // Value domain across every series (and every highlight).
    let mut vmin = f64::INFINITY;
    let mut vmax = f64::NEG_INFINITY;
    let mut stacked_sum_min = 0.0f64;
    let mut stacked_sum_max = 0.0f64;
    for s in dv.series.iter() {
        let mut pos = 0.0;
        let mut neg = 0.0;
        for v in &s.values {
            if let Some(x) = v.as_f64() {
                vmin = vmin.min(x);
                vmax = vmax.max(x);
                if visual.format.stacked {
                    if x >= 0.0 {
                        pos += x;
                    } else {
                        neg += x;
                    }
                }
            }
        }
        for h in &s.highlights {
            if let Some(h) = h {
                vmin = vmin.min(*h);
                vmax = vmax.max(*h);
            }
        }
        stacked_sum_min = stacked_sum_min.min(neg);
        stacked_sum_max = stacked_sum_max.max(pos);
    }
    if visual.format.stacked {
        vmin = stacked_sum_min;
        vmax = stacked_sum_max.max(0.0);
    }
    if !vmin.is_finite() || !vmax.is_finite() {
        empty_state(scene, theme, plot, "No numeric values");
        return;
    }
    let include_zero = !line_like || vmin >= 0.0;
    let (mut dom_lo, mut dom_hi) = nice_domain(
        vmin,
        vmax,
        recommended_y_ticks(plot.h) as usize,
        include_zero,
    );
    if let Some(v) = visual.format.value_min {
        dom_lo = v;
    }
    if let Some(v) = visual.format.value_max {
        dom_hi = v;
    }
    if (dom_hi - dom_lo).abs() < 1e-12 {
        dom_hi = dom_lo + 1.0;
    }

    let value_ticks_count = recommended_y_ticks(if horizontal { plot.w } else { plot.h }) as usize;
    let value_ticks: Vec<f64> = crate::scale::ticks(dom_lo, dom_hi, value_ticks_count.max(2));
    let tick_labels: Vec<String> = value_ticks
        .iter()
        .map(|v| fmt_tick(visual, dv, *v, true))
        .collect();
    let max_tick_w = tick_labels
        .iter()
        .map(|s| text_width(s, AXIS_TEXT))
        .fold(0.0f32, f32::max);

    let cat_axis_h = if visual.format.show_category_axis {
        AXIS_TEXT
            + 10.0
            + visual
                .format
                .category_axis_title
                .as_ref()
                .map(|_| 14.0)
                .unwrap_or(0.0)
    } else {
        0.0
    };
    let cat_label_w = if horizontal {
        dv.categories
            .iter()
            .take(40)
            .map(|r| {
                text_width(
                    &r.first().map(|v| v.as_text()).unwrap_or_default(),
                    AXIS_TEXT,
                )
            })
            .fold(0.0f32, f32::max)
            + 12.0
    } else {
        0.0
    };
    let val_axis_w = if horizontal {
        cat_label_w.clamp(MIN_LEFT, 138.0)
    } else if visual.format.show_value_axis {
        (max_tick_w + 10.0).clamp(MIN_LEFT, MAX_LEFT)
    } else {
        12.0
    };

    let (inner, vscale) = if horizontal {
        let inner = plot.inset(val_axis_w, 6.0, 10.0, cat_axis_h + 4.0);
        let s = LinearScale::new((dom_lo, dom_hi), (inner.x, inner.right()));
        (inner, s)
    } else {
        let inner = plot.inset(val_axis_w, 8.0, 12.0, cat_axis_h + 4.0);
        let s = LinearScale::new((dom_lo, dom_hi), (inner.bottom(), inner.y));
        (inner, s)
    };
    if inner.w < 20.0 || inner.h < 16.0 {
        return;
    }

    // Gridlines behind the marks.
    if visual.format.gridlines && visual.format.show_value_axis {
        for v in &value_ticks {
            if horizontal {
                let x = vscale.map(*v);
                scene.push(Item::Line {
                    points: vec![Point::new(x, inner.y), Point::new(x, inner.bottom())],
                    stroke: theme.grid.clone(),
                    width: 1.0,
                    dash: Some((2.0, 3.0)),
                    opacity: 1.0,
                });
            } else {
                let y = vscale.map(*v);
                scene.push(Item::Line {
                    points: vec![Point::new(inner.x, y), Point::new(inner.right(), y)],
                    stroke: theme.grid.clone(),
                    width: 1.0,
                    dash: Some((2.0, 3.0)),
                    opacity: 1.0,
                });
            }
        }
    }

    let has_selection = has_any_highlight(dv);
    let band = BandScale::new(
        n.max(1),
        if horizontal { inner.y } else { inner.x },
        if horizontal {
            inner.bottom()
        } else {
            inner.right()
        },
        if line_like { 0.0 } else { 0.22 },
        0.06,
    );

    if line_like {
        draw_lines(
            scene,
            visual,
            dv,
            theme,
            inner,
            &vscale,
            &band,
            time_axis,
            &colors,
            has_selection,
        );
    } else if horizontal {
        draw_horizontal_bars(
            scene,
            visual,
            dv,
            theme,
            inner,
            &vscale,
            &band,
            &colors,
            has_selection,
        );
    } else {
        draw_columns(
            scene,
            visual,
            dv,
            theme,
            inner,
            &vscale,
            &band,
            &colors,
            has_selection,
        );
    }

    // Axis lines and labels.
    if visual.format.show_value_axis {
        if horizontal {
            scene.push(Item::Line {
                points: vec![
                    Point::new(inner.x, inner.y),
                    Point::new(inner.x, inner.bottom()),
                ],
                stroke: theme.axis.clone(),
                width: 1.0,
                dash: None,
                opacity: 1.0,
            });
            for (i, v) in value_ticks.iter().enumerate() {
                let x = vscale.map(*v);
                scene.push(Item::Line {
                    points: vec![
                        Point::new(x, inner.bottom()),
                        Point::new(x, inner.bottom() + TICK_SIZE),
                    ],
                    stroke: theme.axis.clone(),
                    width: 1.0,
                    dash: None,
                    opacity: 1.0,
                });
                scene.push(Item::text(
                    x,
                    inner.bottom() + TICK_SIZE + 4.0,
                    &tick_labels[i],
                    AXIS_TEXT,
                    &theme.muted,
                    Anchor::Middle,
                ));
            }
        } else {
            scene.push(Item::Line {
                points: vec![
                    Point::new(inner.x, inner.y),
                    Point::new(inner.x, inner.bottom()),
                ],
                stroke: theme.axis.clone(),
                width: 1.0,
                dash: None,
                opacity: 1.0,
            });
            for (i, v) in value_ticks.iter().enumerate() {
                let y = vscale.map(*v);
                scene.push(Item::Line {
                    points: vec![Point::new(inner.x - TICK_SIZE, y), Point::new(inner.x, y)],
                    stroke: theme.axis.clone(),
                    width: 1.0,
                    dash: None,
                    opacity: 1.0,
                });
                scene.push(Item::text(
                    inner.x - TICK_SIZE - 3.0,
                    y,
                    &tick_labels[i],
                    AXIS_TEXT,
                    &theme.muted,
                    Anchor::End,
                ));
            }
        }
    }

    // Category axis.
    if visual.format.show_category_axis {
        if horizontal {
            for i in 0..n {
                let y = band.center(i);
                let label = category_label(dv, i, 0);
                let max_w = (val_axis_w - 8.0).max(30.0);
                let label = truncate_to_width(&label, AXIS_TEXT, max_w);
                scene.push(Item::text(
                    inner.x - 4.0,
                    y,
                    label,
                    AXIS_TEXT,
                    &theme.muted,
                    Anchor::End,
                ));
            }
        } else {
            let idxs = ordinal_tick_indices(n, recommended_x_ticks(inner.w) as usize);
            for i in idxs {
                let x = if time_axis {
                    let ms = dv
                        .categories
                        .get(i)
                        .and_then(|r| r.first())
                        .and_then(|v| {
                            if let Value::Date(ms) = v {
                                Some(*ms)
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    vscale_time_x(inner, dv, ms)
                } else {
                    band.center(i)
                };
                let label = category_label(dv, i, 0);
                let label =
                    truncate_to_width(&label, AXIS_TEXT, (band.bandwidth() * 2.0).max(40.0));
                scene.push(Item::text(
                    x,
                    inner.bottom() + TICK_SIZE + 4.0,
                    label,
                    AXIS_TEXT,
                    &theme.muted,
                    Anchor::Middle,
                ));
            }
        }
        if let Some(t) = &visual.format.category_axis_title {
            scene.push(Item::text(
                inner.center().x,
                body.bottom() - 2.0,
                truncate_to_width(t, AXIS_TEXT, body.w),
                AXIS_TEXT,
                &theme.muted,
                Anchor::Middle,
            ));
        }
    }
    if let Some(t) = &visual.format.value_axis_title {
        scene.push(Item::text(
            inner.x,
            inner.y - 6.0,
            truncate_to_width(t, AXIS_TEXT, inner.w),
            AXIS_TEXT,
            &theme.muted,
            Anchor::Start,
        ));
    }

    // Zero line on top of gridlines for mixed-sign values.
    if dom_lo < 0.0 && dom_hi > 0.0 {
        let z = vscale.map(0.0);
        if horizontal {
            scene.push(Item::line(
                vec![Point::new(z, inner.y), Point::new(z, inner.bottom())],
                theme.axis.clone(),
                1.0,
            ));
        } else {
            scene.push(Item::line(
                vec![Point::new(inner.x, z), Point::new(inner.right(), z)],
                theme.axis.clone(),
                1.0,
            ));
        }
    }
}

fn vscale_time_x(inner: Rect, dv: &DataView, ms: i64) -> f32 {
    let (lo, hi) = time_domain(dv);
    if (hi - lo).abs() < 1.0 {
        return inner.x + inner.w / 2.0;
    }
    let t = (ms as f64 - lo) / (hi - lo);
    inner.x + inner.w * t as f32
}

fn time_domain(dv: &DataView) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for r in &dv.categories {
        if let Some(Value::Date(ms)) = r.first() {
            lo = lo.min(*ms as f64);
            hi = hi.max(*ms as f64);
        }
    }
    if !lo.is_finite() {
        (0.0, 1.0)
    } else {
        (lo, hi)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_columns(
    scene: &mut Scene,
    visual: &Visual,
    dv: &DataView,
    theme: &Theme,
    inner: Rect,
    vscale: &LinearScale,
    band: &BandScale,
    colors: &[String],
    has_selection: bool,
) {
    let n = dv.categories.len();
    let m = dv.series.len().max(1);
    let stacked = visual.format.stacked;
    let group_band = BandScale::new(m, 0.0, band.bandwidth(), 0.12, 0.0);
    let mut stacks_pos = vec![0.0f64; n];
    let mut stacks_neg = vec![0.0f64; n];

    for (si, s) in dv.series.iter().enumerate() {
        for i in 0..n {
            let Some(raw) = s.values.get(i) else { continue };
            let Some(v) = raw.as_f64() else { continue };
            let (x, w) = if stacked {
                (band.band_start(i), band.bandwidth())
            } else {
                let gx = band.band_start(i) + group_band.band_start(si);
                (gx, group_band.bandwidth().max(1.0))
            };
            let (base, top) = if stacked {
                let base = if v >= 0.0 {
                    stacks_pos[i]
                } else {
                    stacks_neg[i]
                };
                let top = base + v;
                if v >= 0.0 {
                    stacks_pos[i] = top;
                } else {
                    stacks_neg[i] = top;
                }
                (base, top)
            } else {
                (0.0, v)
            };
            let y0 = vscale.map(base);
            let y1 = vscale.map(top);
            let rect = Rect::new(x, y0.min(y1), w.max(1.0), (y0 - y1).abs().max(1.0));
            let hl = s.highlights.get(i).copied().flatten();
            let opacity = dim(has_selection, hl.is_some());
            let color = if is_others(&s.name) {
                theme.muted.clone()
            } else {
                colors.get(si).cloned().unwrap_or_else(|| theme.color(si))
            };
            scene.push(Item::Rect {
                rect,
                fill: Some(color.clone()),
                stroke: None,
                stroke_width: 0.0,
                radius: 2.0,
                opacity,
            });
            // Highlighted portion as an overlay from zero (Power BI draws the
            // selected slice over the unfiltered bar).
            if let Some(h) = hl {
                if has_selection && (h - v).abs() > 1e-9 {
                    let (hb, ht) = if stacked { (base, base + h) } else { (0.0, h) };
                    let hy0 = vscale.map(hb);
                    let hy1 = vscale.map(ht);
                    let hrect = Rect::new(rect.x, hy0.min(hy1), rect.w, (hy0 - hy1).abs().max(1.0));
                    scene.push(Item::Rect {
                        rect: hrect,
                        fill: Some(color.clone()),
                        stroke: None,
                        stroke_width: 0.0,
                        radius: 2.0,
                        opacity: 1.0,
                    });
                }
            }
            scene.hits.push(Hit {
                rect,
                visual_id: visual.id.clone(),
                category: Some(category_label(dv, i, 0)),
                series: Some(s.name.clone()),
                value: Some(v),
                label: None,
                extra: vec![],
            });
            if visual.format.data_labels {
                let label = fmt_value(visual, dv, raw, true);
                let ly = match visual.format.label_position {
                    LabelPosition::InsideEnd => {
                        if v >= 0.0 {
                            rect.y + 9.0
                        } else {
                            rect.bottom() - 9.0
                        }
                    }
                    LabelPosition::Center => rect.center().y,
                    _ => {
                        if v >= 0.0 {
                            rect.y - 8.0
                        } else {
                            rect.bottom() + 8.0
                        }
                    }
                };
                if ly > inner.y - 4.0 && ly < inner.bottom() + 10.0 {
                    scene.push(Item::text(
                        rect.center().x,
                        ly,
                        label,
                        LABEL_TEXT,
                        if visual.format.label_position == LabelPosition::InsideEnd {
                            "#FFFFFF".to_string()
                        } else {
                            theme.text.clone()
                        },
                        Anchor::Middle,
                    ));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_horizontal_bars(
    scene: &mut Scene,
    visual: &Visual,
    dv: &DataView,
    theme: &Theme,
    _inner: Rect,
    vscale: &LinearScale,
    band: &BandScale,
    colors: &[String],
    has_selection: bool,
) {
    let n = dv.categories.len();
    let m = dv.series.len().max(1);
    let stacked = visual.format.stacked;
    let group_band = BandScale::new(m, 0.0, band.bandwidth(), 0.16, 0.0);
    let mut stacks = vec![0.0f64; n];
    for (si, s) in dv.series.iter().enumerate() {
        for i in 0..n {
            let Some(raw) = s.values.get(i) else { continue };
            let Some(v) = raw.as_f64() else { continue };
            let (y, h) = if stacked {
                (band.band_start(i), band.bandwidth())
            } else {
                let gy = band.band_start(i) + group_band.band_start(si);
                (gy, group_band.bandwidth().max(1.0))
            };
            let (base, tip) = if stacked {
                let base = stacks[i];
                stacks[i] += v;
                (base, base + v)
            } else {
                (0.0, v)
            };
            let x0 = vscale.map(base);
            let x1 = vscale.map(tip);
            let rect = Rect::new(x0.min(x1), y, (x0 - x1).abs().max(1.0), h.max(1.0));
            let hl = s.highlights.get(i).copied().flatten();
            let opacity = dim(has_selection, hl.is_some());
            let color = if is_others(&s.name) {
                theme.muted.clone()
            } else {
                colors.get(si).cloned().unwrap_or_else(|| theme.color(si))
            };
            scene.push(Item::Rect {
                rect,
                fill: Some(color.clone()),
                stroke: None,
                stroke_width: 0.0,
                radius: 2.0,
                opacity,
            });
            if let Some(h) = hl {
                if has_selection {
                    let (hb, ht) = if stacked { (base, base + h) } else { (0.0, h) };
                    let hx0 = vscale.map(hb);
                    let hx1 = vscale.map(ht);
                    let hrect = Rect::new(hx0.min(hx1), rect.y, (hx0 - hx1).abs().max(1.0), rect.h);
                    scene.push(Item::Rect {
                        rect: hrect,
                        fill: Some(color.clone()),
                        stroke: None,
                        stroke_width: 0.0,
                        radius: 2.0,
                        opacity: 1.0,
                    });
                }
            }
            scene.hits.push(Hit {
                rect,
                visual_id: visual.id.clone(),
                category: Some(category_label(dv, i, 0)),
                series: Some(s.name.clone()),
                value: Some(v),
                label: None,
                extra: vec![],
            });
            if visual.format.data_labels {
                let label = fmt_value(visual, dv, raw, true);
                let lx = match visual.format.label_position {
                    LabelPosition::InsideEnd => {
                        if v >= 0.0 {
                            rect.right() - 4.0
                        } else {
                            rect.x + 4.0
                        }
                    }
                    LabelPosition::Center => rect.center().x,
                    _ => {
                        if v >= 0.0 {
                            rect.right() + 4.0
                        } else {
                            rect.x - 4.0
                        }
                    }
                };
                let anchor = match visual.format.label_position {
                    LabelPosition::InsideEnd => Anchor::End,
                    LabelPosition::Center => Anchor::Middle,
                    _ => {
                        if v >= 0.0 {
                            Anchor::Start
                        } else {
                            Anchor::End
                        }
                    }
                };
                scene.push(Item::text(
                    lx,
                    rect.center().y,
                    label,
                    LABEL_TEXT,
                    if visual.format.label_position == LabelPosition::InsideEnd {
                        "#FFFFFF".to_string()
                    } else {
                        theme.text.clone()
                    },
                    anchor,
                ));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_lines(
    scene: &mut Scene,
    visual: &Visual,
    dv: &DataView,
    theme: &Theme,
    inner: Rect,
    vscale: &LinearScale,
    band: &BandScale,
    time_axis: bool,
    colors: &[String],
    has_selection: bool,
) {
    let n = dv.categories.len();
    let x_of = |i: usize| -> f32 {
        if time_axis {
            let ms = dv
                .categories
                .get(i)
                .and_then(|r| r.first())
                .and_then(|v| {
                    if let Value::Date(ms) = v {
                        Some(*ms)
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            vscale_time_x(inner, dv, ms)
        } else {
            band.center(i)
        }
    };
    for (si, s) in dv.series.iter().enumerate() {
        let color = colors.get(si).cloned().unwrap_or_else(|| theme.color(si));
        let pts: Vec<Point> = (0..n)
            .filter_map(|i| {
                s.values
                    .get(i)
                    .and_then(|v| v.as_f64())
                    .map(|v| Point::new(x_of(i), vscale.map(v)))
            })
            .collect();
        if pts.len() >= 2 {
            if visual.kind == VisualKind::Area {
                let mut poly = vec![Point::new(pts[0].x, vscale.map(0.0f64))];
                poly.extend(pts.iter().copied());
                poly.push(Point::new(pts.last().unwrap().x, vscale.map(0.0f64)));
                scene.push(Item::Poly {
                    points: poly,
                    fill: Some(color.clone()),
                    stroke: None,
                    stroke_width: 0.0,
                    opacity: if has_selection { 0.14 } else { 0.22 },
                });
            }
            scene.push(Item::Line {
                points: pts.clone(),
                stroke: color.clone(),
                width: if has_selection { 2.0 } else { 2.4 },
                dash: None,
                opacity: if has_selection { 0.5 } else { 1.0 },
            });
        }
        if visual.format.show_points || has_selection || n <= 24 {
            for (i, s_v) in s.values.iter().enumerate() {
                let Some(v) = s_v.as_f64() else { continue };
                let hl = s.highlights.get(i).copied().flatten().is_some();
                let p = Point::new(x_of(i), vscale.map(v));
                scene.push(Item::Circle {
                    cx: p.x,
                    cy: p.y,
                    r: if hl { 4.0 } else { 3.0 },
                    fill: color.clone(),
                    stroke: Some("#FFFFFF".into()),
                    stroke_width: 1.0,
                    opacity: dim(has_selection, hl),
                });
                if visual.format.data_labels {
                    scene.push(Item::text(
                        p.x,
                        p.y - 9.0,
                        fmt_value(visual, dv, s_v, true),
                        LABEL_TEXT,
                        &theme.text,
                        Anchor::Middle,
                    ));
                }
                scene.hits.push(Hit {
                    rect: Rect::new(p.x - 8.0, p.y - 8.0, 16.0, 16.0),
                    visual_id: visual.id.clone(),
                    category: Some(category_label(dv, i, 0)),
                    series: Some(s.name.clone()),
                    value: Some(v),
                    label: None,
                    extra: vec![],
                });
            }
        }
    }
}

fn legend_rows(names: &[String], width: f32, size: f32) -> usize {
    let mut rows = 1;
    let mut used = 0.0;
    for n in names {
        let w = text_width(n, size) + SWATCH + 14.0;
        if used + w > width && used > 0.0 {
            rows += 1;
            used = 0.0;
        }
        used += w;
    }
    rows
}

fn draw_legend(
    scene: &mut Scene,
    names: &[String],
    colors: &[String],
    theme: &Theme,
    area: Rect,
    size: f32,
) {
    let mut x = area.x;
    let mut y = area.y + LEGEND_ROW / 2.0 + 2.0;
    for (i, n) in names.iter().enumerate() {
        let w = text_width(n, size) + SWATCH + 14.0;
        if x + w > area.right() && x > area.x {
            x = area.x;
            y += LEGEND_ROW;
        }
        scene.push(Item::Rect {
            rect: Rect::new(x, y - SWATCH / 2.0, SWATCH, SWATCH),
            fill: Some(colors.get(i).cloned().unwrap_or_else(|| theme.color(i))),
            stroke: None,
            stroke_width: 0.0,
            radius: 2.0,
            opacity: 1.0,
        });
        scene.push(Item::text(
            x + SWATCH + 5.0,
            y,
            truncate_to_width(n, size, (area.right() - x - SWATCH - 8.0).max(24.0)),
            size,
            &theme.muted,
            Anchor::Start,
        ));
        x += w;
    }
}

// ---------------------------------------------------------------------------
// Scatter
// ---------------------------------------------------------------------------

fn scatter(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    if dv.series.len() < 2 {
        empty_state(scene, theme, body, "Scatter needs two numeric values");
        return;
    }
    let xs: Vec<f64> = dv.series[0]
        .values
        .iter()
        .filter_map(|v| v.as_f64())
        .collect();
    let ys: Vec<f64> = dv.series[1]
        .values
        .iter()
        .filter_map(|v| v.as_f64())
        .collect();
    let n = xs.len().min(ys.len()).min(dv.categories.len());
    if n == 0 {
        empty_state(scene, theme, body, "No numeric values");
        return;
    }
    let (xmin, xmax) = xs
        .iter()
        .take(n)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(*v), b.max(*v))
        });
    let (ymin, ymax) = ys
        .iter()
        .take(n)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(*v), b.max(*v))
        });
    let (xlo, xhi) = nice_domain(xmin, xmax, 5, false);
    let (ylo, yhi) = nice_domain(ymin, ymax, 5, false);
    let x_axis_w = 38.0;
    let inner = body.inset(x_axis_w, 8.0, 14.0, 24.0);
    if inner.w < 20.0 || inner.h < 20.0 {
        return;
    }
    let sx = LinearScale::new((xlo, xhi), (inner.x, inner.right()));
    let sy = LinearScale::new((ylo, yhi), (inner.bottom(), inner.y));
    for i in 0..=4 {
        let gx = inner.x + inner.w * i as f32 / 4.0;
        scene.push(Item::line(
            vec![Point::new(gx, inner.y), Point::new(gx, inner.bottom())],
            theme.grid.clone(),
            1.0,
        ));
        let gy = inner.y + inner.h * i as f32 / 4.0;
        scene.push(Item::line(
            vec![Point::new(inner.x, gy), Point::new(inner.right(), gy)],
            theme.grid.clone(),
            1.0,
        ));
        let xv = xlo + (xhi - xlo) * i as f64 / 4.0;
        scene.push(Item::text(
            gx,
            inner.bottom() + 10.0,
            format_compact(xv),
            AXIS_TEXT,
            &theme.muted,
            Anchor::Middle,
        ));
        let yv = ylo + (yhi - ylo) * i as f64 / 4.0;
        scene.push(Item::text(
            inner.x - 5.0,
            inner.bottom() - inner.h * i as f32 / 4.0,
            format_compact(yv),
            AXIS_TEXT,
            &theme.muted,
            Anchor::End,
        ));
    }
    let sizes: Vec<f64> = if dv.series.len() > 2 {
        dv.series[2]
            .values
            .iter()
            .map(|v| v.as_f64().unwrap_or(0.0))
            .collect()
    } else {
        vec![]
    };
    let max_size = sizes.iter().cloned().fold(0.0f64, f64::max).max(1.0);
    let has_selection = has_any_highlight(dv);
    for i in 0..n {
        let p = Point::new(sx.map(xs[i]), sy.map(ys[i]));
        let r = if sizes.is_empty() {
            4.0
        } else {
            3.0 + 8.0 * (sizes.get(i).copied().unwrap_or(0.0) / max_size).sqrt() as f32
        };
        let color = series_color(visual, theme, 0);
        let hl = dv.series[0].highlights.get(i).copied().flatten().is_some();
        scene.push(Item::Circle {
            cx: p.x,
            cy: p.y,
            r,
            fill: color,
            stroke: Some("#FFFFFF".into()),
            stroke_width: 1.0,
            opacity: dim(has_selection, hl),
        });
        scene.hits.push(Hit {
            rect: Rect::new(p.x - r, p.y - r, r * 2.0, r * 2.0),
            visual_id: visual.id.clone(),
            category: Some(category_label(dv, i, 0)),
            series: Some(dv.series[0].name.clone()),
            value: Some(ys[i]),
            label: None,
            extra: vec![(
                dv.series[0].name.clone(),
                fmt_value(visual, dv, &Value::Number(xs[i]), false),
            )],
        });
    }
    if let Some(t) = &visual.format.value_axis_title {
        scene.push(Item::text(
            inner.center().x,
            body.bottom() - 2.0,
            t,
            AXIS_TEXT,
            &theme.muted,
            Anchor::Middle,
        ));
    }
}

// ---------------------------------------------------------------------------
// Pie / donut
// ---------------------------------------------------------------------------

fn pie(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect, donut: bool) {
    let Some(series) = dv.series.first() else {
        empty_state(scene, theme, body, "Add a value field");
        return;
    };
    let n = dv.categories.len();
    let values: Vec<f64> = (0..n)
        .map(|i| {
            series
                .values
                .get(i)
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
                .max(0.0)
        })
        .collect();
    let total: f64 = values.iter().sum();
    if total <= 0.0 {
        empty_state(scene, theme, body, "No positive values");
        return;
    }
    let show_legend = visual.format.legend != LegendPosition::None && n > 1;
    let mut area = body;
    if show_legend {
        let lw = 118.0_f32.min(body.w * 0.42);
        let names: Vec<String> = (0..n).map(|i| category_label(dv, i, 0)).collect();
        let colors: Vec<String> = (0..n).map(|i| series_color(visual, theme, i)).collect();
        draw_legend(
            scene,
            &names,
            &colors,
            theme,
            Rect::new(body.right() - lw, body.y, lw, body.h),
            AXIS_TEXT,
        );
        area.w -= lw + 6.0;
    }
    let size = area.w.min(area.h).max(20.0);
    let cx = area.x + area.w / 2.0;
    let cy = area.y + area.h / 2.0;
    let r = size * 0.44;
    let inner_r = if donut { r * 0.56 } else { 0.0 };
    let has_selection = has_any_highlight(dv);
    let mut start = -90.0f32;
    for i in 0..n {
        let v = values[i];
        if v <= 0.0 {
            continue;
        }
        let sweep = (v / total) as f32 * 360.0;
        let color = series_color(visual, theme, i);
        let hl = series.highlights.get(i).copied().flatten();
        scene.push(Item::Arc {
            cx,
            cy,
            r,
            inner_r,
            start_deg: start,
            end_deg: start + sweep,
            fill: color.clone(),
            opacity: if has_selection && hl.is_none() {
                0.3
            } else {
                1.0
            },
        });
        if let Some(hv) = hl {
            if has_selection {
                let hs = (hv.max(0.0) / total) as f32 * 360.0;
                if hs > 0.01 {
                    scene.push(Item::Arc {
                        cx,
                        cy,
                        r,
                        inner_r,
                        start_deg: start,
                        end_deg: start + hs.min(sweep),
                        fill: color.clone(),
                        opacity: 1.0,
                    });
                }
            }
        }
        // Bounding box of the slice for hit testing.
        let (bx, by, bw, bh) = arc_bbox(cx, cy, r, start, sweep);
        scene.hits.push(Hit {
            rect: Rect::new(bx, by, bw, bh),
            visual_id: visual.id.clone(),
            category: Some(category_label(dv, i, 0)),
            series: Some(series.name.clone()),
            value: Some(v),
            label: None,
            extra: vec![("share".into(), format!("{:.1}%", v / total * 100.0))],
        });
        if visual.format.data_labels && sweep > 14.0 {
            let mid = (start + sweep / 2.0).to_radians();
            let lr = (r + inner_r) / 2.0;
            scene.push(Item::text(
                cx + lr * mid.cos(),
                cy + lr * mid.sin(),
                format!("{:.0}%", v / total * 100.0),
                10.0,
                "#FFFFFF",
                Anchor::Middle,
            ));
        }
        start += sweep;
    }
    if donut {
        scene.push(Item::text_bold(
            cx,
            cy - 4.0,
            format_compact(total),
            16.0,
            &theme.text,
            Anchor::Middle,
        ));
        scene.push(Item::text(
            cx,
            cy + 12.0,
            "total",
            9.0,
            &theme.muted,
            Anchor::Middle,
        ));
    }
}

fn arc_bbox(cx: f32, cy: f32, r: f32, start: f32, sweep: f32) -> (f32, f32, f32, f32) {
    let mut pts = vec![(cx, cy)];
    let steps = 12;
    for i in 0..=steps {
        let a = (start + sweep * i as f32 / steps as f32).to_radians();
        pts.push((cx + r * a.cos(), cy + r * a.sin()));
    }
    let minx = pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let maxx = pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let miny = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let maxy = pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    (minx, miny, (maxx - minx).max(1.0), (maxy - miny).max(1.0))
}

// ---------------------------------------------------------------------------
// Table
// ---------------------------------------------------------------------------

fn table(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect) {
    if dv.columns.is_empty() {
        empty_state(scene, theme, body, "Add fields");
        return;
    }
    let row_h = 22.0;
    let header_h = 24.0;
    let max_rows = (((body.h - header_h) / row_h).floor() as usize).max(1);
    let rows = dv.categories.len().min(max_rows);

    let mut widths: Vec<f32> = Vec::new();
    for (ci, col) in dv.columns.iter().enumerate() {
        let head_w = text_width(&col.display, 10.0) + 12.0;
        let mut max_w = head_w;
        for r in 0..rows.min(60) {
            let cell = if ci < dv.categories[r].len() {
                let v = &dv.categories[r][ci];
                format_value(v, col.format.as_deref(), v.type_of())
            } else {
                let si = ci.saturating_sub(dv.categories[r].len());
                let v = dv
                    .series
                    .get(si)
                    .and_then(|s| s.values.get(r))
                    .cloned()
                    .unwrap_or(Value::Null);
                format_value(&v, col.format.as_deref(), v.type_of())
            };
            max_w = max_w.max(text_width(&cell, 10.0) + 12.0);
        }
        widths.push(max_w.min(body.w * 0.5));
    }
    let total_w: f32 = widths.iter().sum();
    if total_w > body.w {
        let scale = body.w / total_w;
        for w in &mut widths {
            *w *= scale;
        }
    }
    let mut x = body.x;
    scene.push(Item::Rect {
        rect: Rect::new(
            body.x,
            body.y,
            body.w.min(widths.iter().sum::<f32>()),
            header_h,
        ),
        fill: Some(theme.background.clone()),
        stroke: None,
        stroke_width: 0.0,
        radius: 0.0,
        opacity: 1.0,
    });
    for (ci, col) in dv.columns.iter().enumerate() {
        scene.push(Item::text_bold(
            x + 8.0,
            body.y + header_h / 2.0,
            truncate_to_width(&col.display, 10.0, widths[ci] - 10.0),
            10.0,
            &theme.muted,
            Anchor::Start,
        ));
        x += widths[ci];
    }
    scene.push(Item::line(
        vec![
            Point::new(body.x, body.y + header_h),
            Point::new(body.x + widths.iter().sum::<f32>(), body.y + header_h),
        ],
        theme.grid.clone(),
        1.0,
    ));
    let table_has_selection = has_any_highlight(dv);
    for r in 0..rows {
        let y = body.y + header_h + r as f32 * row_h;
        let row_dim = if table_has_selection
            && !dv
                .series
                .iter()
                .any(|s| s.highlights.get(r).copied().flatten().is_some())
        {
            0.35
        } else {
            1.0
        };
        if r % 2 == 1 {
            scene.push(Item::Rect {
                rect: Rect::new(body.x, y, widths.iter().sum::<f32>(), row_h),
                fill: Some(theme.background.clone()),
                stroke: None,
                stroke_width: 0.0,
                radius: 0.0,
                opacity: 0.6,
            });
        }
        let mut cx = body.x;
        for (ci, col) in dv.columns.iter().enumerate() {
            let (val, is_num) = if ci < dv.categories[r].len() {
                (
                    dv.categories[r][ci].clone(),
                    dv.categories[r][ci].as_f64().is_some(),
                )
            } else {
                let si = ci.saturating_sub(dv.categories[r].len());
                let s = dv.series.get(si);
                let v = s
                    .and_then(|s| s.values.get(r))
                    .cloned()
                    .unwrap_or(Value::Null);
                (v, true)
            };
            let text = format_value(&val, col.format.as_deref(), val.type_of());
            let text = truncate_to_width(&text, 10.0, widths[ci] - 12.0);
            let anchor = if is_num { Anchor::End } else { Anchor::Start };
            let tx = if is_num {
                cx + widths[ci] - 8.0
            } else {
                cx + 8.0
            };
            let mut item = Item::text(tx, y + row_h / 2.0, text, 10.0, &theme.text, anchor);
            if row_dim < 1.0 {
                if let Item::Text { opacity, .. } = &mut item {
                    *opacity = row_dim;
                }
            }
            scene.push(item);
            cx += widths[ci];
        }
        scene.hits.push(Hit {
            rect: Rect::new(body.x, y, widths.iter().sum::<f32>(), row_h),
            visual_id: visual.id.clone(),
            category: Some(category_label(dv, r, 0)),
            series: None,
            value: None,
            label: None,
            extra: vec![],
        });
    }
    if dv.categories.len() > rows {
        scene.push(Item::text(
            body.x,
            body.bottom() - 4.0,
            format!("{} of {} rows", rows, dv.categories.len()),
            9.0,
            &theme.muted,
            Anchor::Start,
        ));
    }
}

// ---------------------------------------------------------------------------
// KPI / card
// ---------------------------------------------------------------------------

fn kpi(scene: &mut Scene, visual: &Visual, dv: &DataView, theme: &Theme, body: Rect, trend: bool) {
    let Some(series) = dv.series.first() else {
        empty_state(scene, theme, body, "Add a measure");
        return;
    };
    let v = series.values.first().cloned().unwrap_or(Value::Null);
    let text = fmt_value(visual, dv, &v, false);
    let size = (body.h * 0.34).clamp(20.0, 46.0);
    let x = body.x + if trend { 12.0 } else { 0.0 };
    scene.push(Item::text_bold(
        x,
        body.y + body.h * 0.42,
        text.clone(),
        size,
        &theme.text,
        Anchor::Start,
    ));
    let label = dv
        .columns
        .iter()
        .find(|c| c.is_measure)
        .map(|c| c.display.clone())
        .unwrap_or_else(|| series.name.clone());
    scene.push(Item::text(
        x,
        body.y + body.h * 0.42 + size * 0.78 + 5.0,
        truncate_to_width(&label, 10.0, body.w - (x - body.x)),
        10.0,
        &theme.muted,
        Anchor::Start,
    ));
    if let Some(second) = dv.series.get(1) {
        let text = format!(
            "{}  {}",
            second.name,
            fmt_value(
                visual,
                dv,
                &second.values.first().cloned().unwrap_or(Value::Null),
                false
            )
        );
        scene.push(Item::text(
            x,
            body.y + body.h * 0.42 + size * 0.75 + 20.0,
            truncate_to_width(&text, 9.5, body.w - (x - body.x)),
            9.5,
            &theme.muted,
            Anchor::Start,
        ));
    }
    if trend {
        scene.push(Item::Rect {
            rect: Rect::new(body.x, body.y + 2.0, 3.0, (body.h * 0.5).max(20.0)),
            fill: Some(theme.accent.clone()),
            stroke: None,
            stroke_width: 0.0,
            radius: 2.0,
            opacity: 1.0,
        });
    }
    scene.hits.push(Hit {
        rect: body,
        visual_id: visual.id.clone(),
        category: None,
        series: Some(series.name.clone()),
        value: v.as_f64(),
        label: Some(text),
        extra: vec![],
    });
}

fn text_box(scene: &mut Scene, visual: &Visual, theme: &Theme, body: Rect) {
    let text = visual
        .format
        .title
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            if visual.title.is_empty() {
                "Text box".into()
            } else {
                visual.title.clone()
            }
        });
    let size = visual.format.title_size.max(14.0);
    let line_h = size * 1.45;
    let max_w = body.w.max(40.0);
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if !current.is_empty() && text_width(&candidate, size) > max_w {
            lines.push(current.clone());
            current = word.to_string();
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    let mut y = body.y + size;
    for line in lines {
        if y > body.bottom() {
            break;
        }
        scene.push(Item::text(
            body.x,
            y,
            line,
            size,
            &theme.text,
            Anchor::Start,
        ));
        y += line_h;
    }
}

fn empty_state(scene: &mut Scene, theme: &Theme, area: Rect, message: &str) {
    scene.push(Item::Rect {
        rect: Rect::new(area.x, area.y, area.w, area.h),
        fill: Some(theme.background.clone()),
        stroke: Some(theme.grid.clone()),
        stroke_width: 1.0,
        radius: 6.0,
        opacity: 1.0,
    });
    scene.push(Item::text(
        area.center().x,
        area.center().y,
        message,
        11.0,
        &theme.muted,
        Anchor::Middle,
    ));
}

/// Compose a dashboard preview by rendering every visual into one scene.
pub fn build_dashboard(
    visuals: &[Visual],
    views: &[(String, DataView)],
    theme: &Theme,
    width: f32,
    height: f32,
    background: &str,
) -> Scene {
    let mut scene = Scene::new(width, height, background);
    scene.text_color = theme.text.clone();
    scene.muted_color = theme.muted.clone();
    for v in visuals {
        let Some((_, dv)) = views.iter().find(|(id, _)| *id == v.id) else {
            continue;
        };
        if v.format.show_background {
            scene.push(Item::Rect {
                rect: Rect::new(v.x, v.y, v.w, v.h),
                fill: Some(
                    v.format
                        .background
                        .clone()
                        .unwrap_or_else(|| theme.surface.clone()),
                ),
                stroke: Some(theme.grid.clone()),
                stroke_width: 1.0,
                radius: if v.format.rounded { 8.0 } else { 0.0 },
                opacity: 1.0,
            });
        }
        let sub = build_visual(v, dv, theme, v.w, v.h);
        // The visual paints its own background again; skip the duplicate.
        for mut item in sub.items {
            translate_item(&mut item, v.x, v.y);
            scene.push(item);
        }
        for mut h in sub.hits {
            h.rect.x += v.x;
            h.rect.y += v.y;
            h.visual_id = v.id.clone();
            scene.hits.push(h);
        }
    }
    scene
}

fn translate_item(item: &mut Item, dx: f32, dy: f32) {
    match item {
        Item::Rect { rect, .. } => {
            rect.x += dx;
            rect.y += dy;
        }
        Item::Line { points, .. } | Item::Poly { points, .. } => {
            for p in points {
                p.x += dx;
                p.y += dy;
            }
        }
        Item::Arc { cx, cy, .. } | Item::Circle { cx, cy, .. } => {
            *cx += dx;
            *cy += dy;
        }
        Item::Text { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
    }
}

/// Render a selection hint banner (used when a cross-filter is active).
pub fn selection_banner(scene: &mut Scene, theme: &Theme, text: &str, width: f32) {
    let y = 6.0;
    let w = (text_width(text, 10.0) + 20.0).min(width);
    scene.push(Item::Rect {
        rect: Rect::new(8.0, y, w, 18.0),
        fill: Some(theme.background.clone()),
        stroke: Some(theme.grid.clone()),
        stroke_width: 1.0,
        radius: 9.0,
        opacity: 1.0,
    });
    scene.push(Item::text(
        18.0,
        y + 9.0,
        truncate_to_width(text, 10.0, w - 20.0),
        10.0,
        &theme.muted,
        Anchor::Start,
    ));
}
