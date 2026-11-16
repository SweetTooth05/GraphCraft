//! Scales and tick heuristics.
//!
//! The tick count rules are lifted from Microsoft's shipped
//! `powerbi-visuals-utils-chartutils` package (`lib/axis/axis.js`):
//! x axis -> 3 / 5 / 8 ticks at <300px / <500px / wider, y axis -> 3 / 5 / 8
//! ticks at <150px / <300px / taller. Ordinal axes drop labels with
//! `step = ceil(count / max_ticks)` instead of rotating them.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct LinearScale {
    pub d0: f64,
    pub d1: f64,
    pub r0: f32,
    pub r1: f32,
}

impl LinearScale {
    pub fn new(domain: (f64, f64), range: (f32, f32)) -> Self {
        let (mut d0, mut d1) = domain;
        if !d0.is_finite() {
            d0 = 0.0;
        }
        if !d1.is_finite() {
            d1 = 1.0;
        }
        if (d1 - d0).abs() < 1e-12 {
            d1 = d0 + 1.0;
        }
        Self {
            d0,
            d1,
            r0: range.0,
            r1: range.1,
        }
    }

    pub fn map(&self, v: f64) -> f32 {
        let t = (v - self.d0) / (self.d1 - self.d0);
        self.r0 + (self.r1 - self.r0) * t as f32
    }

    pub fn invert(&self, px: f32) -> f64 {
        let t = (px - self.r0) / (self.r1 - self.r0).abs().max(1e-6);
        self.d0 + (self.d1 - self.d0) * t as f64
    }

    pub fn ticks(&self, count: usize) -> Vec<f64> {
        ticks(self.d0, self.d1, count)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct BandScale {
    pub count: usize,
    pub start: f32,
    pub end: f32,
    /// Fraction of a step used as inner padding.
    pub padding_inner: f32,
    pub padding_outer: f32,
}

impl BandScale {
    pub fn new(count: usize, start: f32, end: f32, padding_inner: f32, padding_outer: f32) -> Self {
        Self {
            count,
            start,
            end,
            padding_inner,
            padding_outer,
        }
    }

    pub fn step(&self) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        let span = (self.end - self.start).abs();
        let n = self.count as f32;
        span / (n - self.padding_inner + 2.0 * self.padding_outer).max(0.0001)
    }

    pub fn bandwidth(&self) -> f32 {
        self.step() * (1.0 - self.padding_inner)
    }

    pub fn band_start(&self, i: usize) -> f32 {
        let s = self.step();
        self.start + s * (self.padding_outer + i as f32)
    }

    pub fn center(&self, i: usize) -> f32 {
        self.band_start(i) + self.bandwidth() / 2.0
    }

    /// Index whose band contains `px`, if any.
    pub fn index_at(&self, px: f32) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        let s = self.step();
        if s <= 0.0 {
            return None;
        }
        let rel = (px - self.start) / s - self.padding_outer;
        let idx = (rel / (1.0 - self.padding_inner).max(0.0001)).floor();
        if idx >= 0.0 && (idx as usize) < self.count {
            Some(idx as usize)
        } else {
            None
        }
    }
}

/// d3-array's tick increment algorithm.
pub fn tick_increment(start: f64, stop: f64, count: usize) -> f64 {
    let step = (stop - start) / count.max(1) as f64;
    let power = step.log10().floor();
    let error = step / 10f64.powf(power);
    let factor = if error >= 50f64.sqrt() {
        10.0
    } else if error >= 10f64.sqrt() {
        5.0
    } else if error >= 2f64.sqrt() {
        2.0
    } else {
        1.0
    };
    let inc = factor * 10f64.powf(power);
    if stop < start { -inc } else { inc }
}

pub fn ticks(start: f64, stop: f64, count: usize) -> Vec<f64> {
    if !start.is_finite() || !stop.is_finite() || count == 0 {
        return vec![];
    }
    if start == stop {
        return vec![start];
    }
    let reverse = stop < start;
    let (a, b) = if reverse {
        (stop, start)
    } else {
        (start, stop)
    };
    let step = tick_increment(a, b, count);
    if step <= 0.0 {
        return vec![a];
    }
    let start_tick = (a / step).ceil() * step;
    let stop_tick = (b / step).floor() * step;
    let n = ((stop_tick - start_tick) / step).round() as i64;
    let precision = (-step.log10().floor()) as i32;
    let mut out = Vec::with_capacity(n.max(0) as usize + 1);
    for i in 0..=n {
        let v = start_tick + i as f64 * step;
        let v = if precision > 0 {
            (v * 10f64.powi(precision)).round() / 10f64.powi(precision)
        } else {
            v
        };
        if v.abs() < step.abs() * 1e-9 {
            out.push(0.0);
        } else {
            out.push(v);
        }
    }
    if reverse {
        out.reverse();
    }
    out
}

/// Expand a domain to round values and optionally include zero.
pub fn nice_domain(min: f64, max: f64, count: usize, include_zero: bool) -> (f64, f64) {
    if !min.is_finite() || !max.is_finite() {
        return (0.0, 1.0);
    }
    let (mut lo, mut hi) = (min, max);
    if include_zero {
        if lo > 0.0 {
            lo = 0.0;
        }
        if hi < 0.0 {
            hi = 0.0;
        }
    }
    if (hi - lo).abs() < 1e-12 {
        let pad = if hi.abs() > 0.0 { hi.abs() * 0.1 } else { 1.0 };
        return (lo - pad, hi + pad);
    }
    let step = tick_increment(lo, hi, count.max(1));
    let nice_lo = if lo < 0.0 {
        -(((-lo) / step).ceil() * step)
    } else {
        (lo / step).floor() * step
    };
    let nice_hi = if hi > 0.0 {
        (hi / step).ceil() * step
    } else {
        -(((-hi) / step).ceil() * step)
    };
    (nice_lo, nice_hi)
}

pub fn recommended_x_ticks(width: f32) -> usize {
    if width < 300.0 {
        3
    } else if width < 500.0 {
        5
    } else {
        8
    }
}

pub fn recommended_y_ticks(height: f32) -> usize {
    if height < 150.0 {
        3
    } else if height < 300.0 {
        5
    } else {
        8
    }
}

/// Ordinal label skipping, mirroring `getRecommendedTickValuesForAnOrdinalRange`.
pub fn ordinal_tick_indices(count: usize, max_ticks: usize) -> Vec<usize> {
    if max_ticks == 0 || count == 0 {
        return vec![];
    }
    if max_ticks >= count {
        return (0..count).collect();
    }
    let step = (count as f64 / max_ticks as f64).ceil() as usize;
    (0..count).step_by(step.max(1)).collect()
}

/// Approximate text width. The same estimate drives layout, SVG export and the
/// GPU renderer so a visual is identical everywhere.
pub fn text_width(text: &str, size: f32) -> f32 {
    let mut w = 0.0;
    for ch in text.chars() {
        w += match ch {
            'i' | 'l' | 'j' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.30,
            'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' | ' ' => 0.38,
            'm' | 'w' | 'M' | 'W' => 0.86,
            c if c.is_ascii_uppercase() => 0.66,
            c if c.is_ascii_digit() => 0.56,
            c if c as u32 > 0x2E80 => 1.0,
            _ => 0.53,
        };
    }
    w * size
}

/// Truncate to fit `max_width`, appending an ellipsis when needed.
pub fn truncate_to_width(text: &str, size: f32, max_width: f32) -> String {
    if text_width(text, size) <= max_width {
        return text.to_string();
    }
    let ellipsis_w = text_width("…", size);
    let mut out = String::new();
    for ch in text.chars() {
        let next_w = text_width(&out, size) + text_width(&ch.to_string(), size);
        if next_w + ellipsis_w > max_width {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        out.push('…');
    } else {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d3_ticks() {
        assert_eq!(ticks(0.0, 10.0, 5), vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        let t = ticks(0.0, 1.0, 5);
        assert_eq!(t.len(), 6);
        assert!((t[1] - 0.2).abs() < 1e-9);
    }

    #[test]
    fn nice_domains_include_zero_for_bars() {
        let (lo, hi) = nice_domain(1200.0, 4800.0, 5, true);
        assert_eq!(lo, 0.0);
        assert!(hi >= 4800.0);
        let (lo, hi) = nice_domain(0.13, 0.61, 5, false);
        assert!(lo <= 0.13 && hi >= 0.61);
    }

    #[test]
    fn ordinal_skipping_matches_powerbi_rule() {
        // ceil(24 / 8) = 3 -> every third label
        assert_eq!(
            ordinal_tick_indices(24, 8),
            vec![0, 3, 6, 9, 12, 15, 18, 21]
        );
        assert_eq!(ordinal_tick_indices(3, 8), vec![0, 1, 2]);
    }

    #[test]
    fn tick_counts_match_chartutils() {
        assert_eq!(recommended_x_ticks(280.0), 3);
        assert_eq!(recommended_x_ticks(420.0), 5);
        assert_eq!(recommended_x_ticks(900.0), 8);
        assert_eq!(recommended_y_ticks(140.0), 3);
        assert_eq!(recommended_y_ticks(280.0), 5);
        assert_eq!(recommended_y_ticks(600.0), 8);
    }

    #[test]
    fn band_scale_hit_testing() {
        let s = BandScale::new(4, 0.0, 400.0, 0.2, 0.1);
        assert_eq!(s.index_at(s.center(2)), Some(2));
        assert_eq!(s.index_at(-5.0), None);
        assert!(s.bandwidth() > 0.0);
    }

    #[test]
    fn truncation() {
        let t = truncate_to_width("A very long category label", 10.0, 60.0);
        assert!(t.ends_with('…'));
        assert!(text_width(&t, 10.0) <= 61.0);
    }
}
