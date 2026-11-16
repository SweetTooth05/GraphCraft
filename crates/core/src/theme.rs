//! Colour palettes and the light/dark surfaces.
//!
//! `powerbi` uses the exact first colours of the CY23SU08 base theme found in
//! the report package (`dataColors[0..7]`), so a GraphCraft chart can sit next
//! to a Power BI chart and match. The other palettes are GraphCraft's own.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub colors: Vec<String>,
    pub background: String,
    pub surface: String,
    pub text: String,
    pub muted: String,
    pub grid: String,
    pub axis: String,
    pub accent: String,
    pub good: String,
    pub bad: String,
}

pub fn palette_names() -> &'static [&'static str] {
    &["powerbi", "graphcraft", "editorial", "mono", "vivid"]
}

pub fn palette(name: &str) -> Vec<String> {
    let colors: &[&str] = match name {
        "powerbi" | "office" | "default" => &[
            "#118DFF", "#12239E", "#E66C37", "#6B007B", "#E044A7", "#744EC2", "#D9B300", "#D64550",
            "#197278", "#1AAB40", "#15C6F4", "#4092FF", "#FFA058", "#BE5DC9", "#F472D0", "#B5A1FF",
        ],
        "graphcraft" => &[
            "#0F766E", "#F59E0B", "#3B82F6", "#DB2777", "#65A30D", "#7C3AED", "#0EA5E9", "#B45309",
            "#14B8A6", "#E11D48", "#6366F1", "#84CC16", "#F97316", "#06B6D4", "#A855F7", "#EAB308",
        ],
        "editorial" => &[
            "#1F2933", "#B91C1C", "#0B7285", "#B7791F", "#4C1D95", "#2F855A", "#9C4221", "#2C5282",
            "#6B46C1", "#C05621", "#276749", "#975A16",
        ],
        "mono" => &[
            "#252423", "#605E5C", "#8A8886", "#A19F9D", "#C8C6C4", "#3B3A39", "#484644", "#797775",
        ],
        "vivid" => &[
            "#FF3B5C", "#00C2A8", "#7C4DFF", "#FFB300", "#00A3FF", "#FF6D00", "#00D26A", "#D500F9",
            "#FF1744", "#2979FF", "#00E5FF", "#FFD600",
        ],
        _ => &["#118DFF", "#12239E", "#E66C37", "#6B007B", "#E044A7"],
    };
    colors.iter().map(|c| c.to_string()).collect()
}

impl Theme {
    pub fn named(name: &str) -> Theme {
        let mut t = Theme::powerbi();
        if let Some(p) = palette_names()
            .iter()
            .find(|p| p.eq_ignore_ascii_case(name))
        {
            t.name = (*p).to_string();
            t.colors = palette(p);
        }
        t
    }

    pub fn powerbi() -> Theme {
        Theme {
            name: "powerbi".into(),
            colors: palette("powerbi"),
            background: "#FFFFFF".into(),
            surface: "#FFFFFF".into(),
            text: "#252423".into(),
            muted: "#605E5C".into(),
            grid: "#E1DFDD".into(),
            axis: "#B3B0AD".into(),
            accent: "#118DFF".into(),
            good: "#1AAB40".into(),
            bad: "#D64554".into(),
        }
    }

    pub fn color(&self, i: usize) -> String {
        if self.colors.is_empty() {
            "#118DFF".into()
        } else {
            self.colors[i % self.colors.len()].clone()
        }
    }
}

/// Relative luminance based contrast helper used by the audit.
pub fn contrast_ratio(a: &str, b: &str) -> f32 {
    let la = luminance(a);
    let lb = luminance(b);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn luminance(hex: &str) -> f32 {
    let (r, g, b) = parse_hex(hex).unwrap_or((0, 0, 0));
    let f = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
}

pub fn parse_hex(hex: &str) -> Option<(u8, u8, u8)> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some((r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powerbi_palette_matches_observed_theme() {
        let t = Theme::powerbi();
        assert_eq!(t.colors[0], "#118DFF");
        assert_eq!(t.colors[1], "#12239E");
        assert_eq!(t.colors[6], "#D9B300");
        assert_eq!(t.background, "#FFFFFF");
        assert_eq!(t.text, "#252423");
    }

    #[test]
    fn contrast_is_sane() {
        assert!(contrast_ratio("#000000", "#FFFFFF") > 20.0);
        assert!(contrast_ratio("#FFFFFF", "#FFFFFF") < 1.1);
    }
}
