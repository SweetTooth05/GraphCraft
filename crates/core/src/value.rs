//! Typed cell values, type inference and Power BI style format strings.
//!
//! Power BI persists a format string next to every query projection (observed in
//! report layouts as `"Format": "\\$#,0.00;(\\$#,0.00);\\$#,0.00"` and
//! `"0.00%;-0.00%;0.00%"`). GraphCraft keeps the same idea: a value plus an
//! optional format string, resolved at render time.

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataType {
    Text,
    Integer,
    Decimal,
    Boolean,
    Date,
    DateTime,
}

impl DataType {
    pub fn is_numeric(self) -> bool {
        matches!(self, DataType::Integer | DataType::Decimal)
    }

    pub fn is_temporal(self) -> bool {
        matches!(self, DataType::Date | DataType::DateTime)
    }

    pub fn label(self) -> &'static str {
        match self {
            DataType::Text => "text",
            DataType::Integer => "integer",
            DataType::Decimal => "decimal",
            DataType::Boolean => "boolean",
            DataType::Date => "date",
            DataType::DateTime => "datetime",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Null,
    Text(String),
    Number(f64),
    Bool(bool),
    /// UTC milliseconds since the Unix epoch. Serialized as a number.
    Date(i64),
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn as_text(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Text(s) => s.clone(),
            Value::Number(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            Value::Bool(b) => b.to_string(),
            Value::Date(ms) => format_date(*ms, "%Y-%m-%d"),
        }
    }

    /// Stable grouping key (f64 is not `Hash`, so groups use this).
    pub fn key(&self) -> String {
        match self {
            Value::Null => "z:".into(),
            Value::Text(s) => format!("t:{s}"),
            Value::Number(n) => format!("n:{:016x}", n.to_bits()),
            Value::Bool(b) => format!("b:{}", if *b { 1 } else { 0 }),
            Value::Date(ms) => format!("d:{ms}"),
        }
    }

    pub fn type_of(&self) -> DataType {
        match self {
            Value::Null => DataType::Text,
            Value::Text(_) => DataType::Text,
            Value::Number(n) => {
                if n.fract() == 0.0 {
                    DataType::Integer
                } else {
                    DataType::Decimal
                }
            }
            Value::Bool(_) => DataType::Boolean,
            Value::Date(_) => DataType::Date,
        }
    }

    /// Comparison used for ordering axes and tables. Null sorts first.
    pub fn cmp_value(&self, other: &Value) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (Value::Null, Value::Null) => Ordering::Equal,
            (Value::Null, _) => Ordering::Less,
            (_, Value::Null) => Ordering::Greater,
            (Value::Number(a), Value::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Value::Date(a), Value::Date(b)) => a.cmp(b),
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            (a, b) => a.as_text().to_lowercase().cmp(&b.as_text().to_lowercase()),
        }
    }
}

/// Canonical bit pattern for a number so that `0.0 == -0.0` and every NaN
/// hash and compare alike.
#[inline]
fn norm_bits(n: f64) -> u64 {
    if n == 0.0 {
        0
    } else if n.is_nan() {
        f64::NAN.to_bits()
    } else {
        n.to_bits()
    }
}

#[inline]
fn hash_value<H: std::hash::Hasher>(v: &Value, state: &mut H) {
    use std::hash::Hash;
    match v {
        Value::Null => 0u8.hash(state),
        Value::Text(s) => {
            1u8.hash(state);
            s.hash(state);
        }
        Value::Number(n) => {
            2u8.hash(state);
            norm_bits(*n).hash(state);
        }
        Value::Bool(b) => {
            3u8.hash(state);
            b.hash(state);
        }
        Value::Date(d) => {
            4u8.hash(state);
            d.hash(state);
        }
    }
}

#[inline]
fn eq_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Text(x), Value::Text(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => norm_bits(*x) == norm_bits(*y),
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Date(x), Value::Date(y)) => x == y,
        _ => false,
    }
}

/// Borrowed, allocation free hash key for a cell. Replaces the old
/// `Value::key()` strings in every hot loop (joins, group-by, distinct count).
#[derive(Clone, Copy, Debug)]
pub struct VKey<'a>(pub &'a Value);

impl std::hash::Hash for VKey<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        hash_value(self.0, state)
    }
}
impl PartialEq for VKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        eq_value(self.0, other.0)
    }
}
impl Eq for VKey<'_> {}

/// Owned counterpart of [`VKey`], for sets that outlive the table borrow.
#[derive(Clone, Debug)]
pub struct ValueKey(pub Value);

impl std::hash::Hash for ValueKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        hash_value(&self.0, state)
    }
}
impl PartialEq for ValueKey {
    fn eq(&self, other: &Self) -> bool {
        eq_value(&self.0, &other.0)
    }
}
impl Eq for ValueKey {}

impl std::borrow::Borrow<Value> for ValueKey {
    fn borrow(&self) -> &Value {
        &self.0
    }
}

impl Value {
    /// Hash + Eq view of this value.
    #[inline]
    pub fn hkey(&self) -> VKey<'_> {
        VKey(self)
    }

    /// Loose equality used by filters: numbers compare numerically, text
    /// compares case-insensitively without allocating.
    #[inline]
    pub fn loose_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Text(a), Value::Text(b)) => a.eq_ignore_ascii_case(b),
            (Value::Null, Value::Null) => true,
            (Value::Date(a), Value::Date(b)) => a == b,
            _ => match (self.as_f64(), other.as_f64()) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-9,
                _ => self.as_text().eq_ignore_ascii_case(&other.as_text()),
            },
        }
    }

    /// DAX style truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0,
            Value::Date(d) => *d != 0,
            Value::Text(s) => !s.is_empty() && !s.eq_ignore_ascii_case("false"),
        }
    }
}

pub fn parse_date(s: &str) -> Option<(i64, DataType)> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    // ISO date / datetime (also accepts a trailing Z).
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some((dt.timestamp_millis(), DataType::DateTime));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some((dt.and_utc().timestamp_millis(), DataType::DateTime));
        }
    }
    for fmt in ["%Y-%m-%d", "%m/%d/%Y", "%d/%m/%Y", "%Y/%m/%d"] {
        if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
            let dt = d.and_hms_opt(0, 0, 0)?;
            return Some((dt.and_utc().timestamp_millis(), DataType::Date));
        }
    }
    None
}

pub fn format_date(ms: i64, fmt: &str) -> String {
    let Some(dt) = Utc.timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    let chrono_fmt = if fmt.contains('%') {
        fmt.to_string()
    } else {
        translate_date_format(fmt)
    };
    dt.format(&chrono_fmt).to_string()
}

/// Translate the subset of Power BI / .NET date patterns used by the app.
fn translate_date_format(fmt: &str) -> String {
    let has_time = fmt.contains(':');
    let mut out = String::new();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|x| **x == c).count();
        match c {
            'y' => out.push_str(if run >= 4 { "%Y" } else { "%y" }),
            'M' => match run {
                1 => out.push_str("%-m"),
                2 => out.push_str("%m"),
                3 => out.push_str("%b"),
                _ => out.push_str("%B"),
            },
            'd' => {
                if run >= 2 {
                    out.push_str("%d")
                } else {
                    out.push_str("%-d")
                }
            }
            'H' | 'h' => out.push_str("%H"),
            'm' if has_time => out.push_str("%M"),
            's' => out.push_str("%S"),
            _ => {
                for _ in 0..run {
                    out.push(c);
                }
            }
        }
        i += run;
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NumberFormat {
    pub decimals: usize,
    pub thousands: bool,
    pub percent: bool,
    pub currency: String,
    pub parens_negative: bool,
    pub prefix: String,
    pub suffix: String,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self {
            decimals: 2,
            thousands: true,
            percent: false,
            currency: String::new(),
            parens_negative: false,
            prefix: String::new(),
            suffix: String::new(),
        }
    }
}

impl NumberFormat {
    pub fn parse(pattern: &str) -> Self {
        let mut f = NumberFormat {
            decimals: 0,
            thousands: false,
            percent: false,
            currency: String::new(),
            parens_negative: pattern.contains('('),
            prefix: String::new(),
            suffix: String::new(),
        };
        let head = pattern.split(';').next().unwrap_or(pattern);
        let mut literal = String::new();
        let mut in_literal_escape = false;
        let mut number_seen = false;
        let mut decimals = 0usize;
        let mut after_dot = false;
        for (idx, ch) in head.char_indices() {
            if in_literal_escape {
                in_literal_escape = false;
                literal.push(ch);
                continue;
            }
            match ch {
                '\\' => in_literal_escape = true,
                '#' | '0' if !in_literal_escape => {
                    number_seen = true;
                    if after_dot {
                        decimals += 1;
                    }
                }
                '.' if !in_literal_escape => after_dot = true,
                ',' if !in_literal_escape => {
                    if number_seen {
                        f.thousands = true;
                    }
                }
                '%' => f.percent = true,
                '$' | '£' | '€' | '¥' => {
                    if !number_seen && literal.trim().is_empty() {
                        f.currency = ch.to_string();
                    } else {
                        literal.push(ch);
                    }
                }
                '(' => f.parens_negative = true,
                ')' => {}
                _ => {
                    if in_literal_escape {
                        in_literal_escape = false;
                        literal.push(ch);
                    } else if ch == ' ' || ch == '"' {
                        // separators in format literals are cosmetic
                    } else {
                        literal.push(ch);
                    }
                    let _ = idx;
                }
            }
        }
        if f.currency.is_empty() {
            f.prefix = literal.trim().to_string();
        }
        f.decimals = decimals;
        f
    }

    pub fn format(&self, n: f64) -> String {
        let mut v = n;
        if self.percent {
            v *= 100.0;
        }
        let negative = v < 0.0;
        let abs = v.abs();
        let mut s = format!("{:.*}", self.decimals, abs);
        if self.thousands {
            s = add_thousands(&s);
        }
        if negative && self.parens_negative {
            let mut out = String::from("(");
            out.push_str(&self.currency);
            out.push_str(&self.prefix);
            out.push_str(&s);
            if self.percent {
                out.push('%');
            }
            out.push(')');
            return out;
        }
        let body = if negative { format!("-{s}") } else { s };
        let mut out = String::new();
        if !self.currency.is_empty() {
            out.push_str(&self.currency);
        }
        out.push_str(&self.prefix);
        out.push_str(&body);
        out.push_str(&self.suffix);
        if self.percent {
            out.push('%');
        }
        out
    }
}

fn add_thousands(s: &str) -> String {
    let (int_part, frac) = match s.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    let mut out = String::new();
    let bytes = int_part.as_bytes();
    for (i, ch) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*ch as char);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

/// Format a value the way a visual would.
pub fn format_value(value: &Value, fmt: Option<&str>, dtype: DataType) -> String {
    match value {
        Value::Null => String::new(),
        Value::Date(ms) => {
            let pattern = fmt.unwrap_or("%Y-%m-%d");
            if pattern.contains('%') {
                format_date(*ms, pattern)
            } else {
                format_date(*ms, pattern)
            }
        }
        Value::Number(n) => match fmt {
            Some(p) if !p.trim().is_empty() => {
                let f = NumberFormat::parse(p);
                f.format(*n)
            }
            _ => {
                if dtype == DataType::Integer || n.fract() == 0.0 {
                    NumberFormat {
                        decimals: 0,
                        thousands: true,
                        percent: false,
                        currency: String::new(),
                        parens_negative: false,
                        prefix: String::new(),
                        suffix: String::new(),
                    }
                    .format(*n)
                } else {
                    NumberFormat::default().format(*n)
                }
            }
        },
        Value::Text(s) => s.clone(),
        Value::Bool(b) => {
            if *b {
                "true".into()
            } else {
                "false".into()
            }
        }
    }
}

/// Compact display units, similar to Power BI's auto display-unit scaling.
pub fn format_compact(n: f64) -> String {
    let abs = n.abs();
    let (div, suffix) = if abs >= 1e12 {
        (1e12, "T")
    } else if abs >= 1e9 {
        (1e9, "B")
    } else if abs >= 1e6 {
        (1e6, "M")
    } else if abs >= 1e3 {
        (1e3, "K")
    } else {
        (1.0, "")
    };
    let v = n / div;
    let decimals = if abs >= 1e3 { 1 } else { 0 };
    let s = format!("{v:.decimals$}");
    let s = s.trim_end_matches(".0").to_string();
    format!("{s}{suffix}")
}

pub fn elapsed_label(from: i64, to: i64) -> String {
    let ms = (to - from).max(0);
    let secs = ms / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}h", secs / 3600)
    }
}

pub fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn day_of_month(ms: i64) -> u32 {
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|d| d.day())
        .unwrap_or(1)
}

pub fn month_of_year(ms: i64) -> u32 {
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|d| d.month())
        .unwrap_or(1)
}

pub fn hour_of_day(ms: i64) -> u32 {
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|d| d.hour())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_number_patterns() {
        let f = NumberFormat::parse("#,0");
        assert_eq!(f.format(1234567.0), "1,234,567");
        let f = NumberFormat::parse("#,0.00");
        assert_eq!(f.format(1234.5), "1,234.50");
        let f = NumberFormat::parse("0.00%");
        assert_eq!(f.format(0.1234), "12.34%");
        assert_eq!(f.format(-0.05), "-5.00%");
    }

    #[test]
    fn parses_currency_with_escapes() {
        let f = NumberFormat::parse("\\$#,0.00;(\\$#,0.00);\\$#,0.00");
        assert_eq!(f.format(1234.5), "$1,234.50");
        assert_eq!(f.format(-20.0), "($20.00)");
    }

    #[test]
    fn formats_dates_in_powerbi_patterns() {
        let ms = parse_date("2024-03-07").unwrap().0;
        assert_eq!(format_date(ms, "MMM yyyy"), "Mar 2024");
        assert_eq!(format_date(ms, "yyyy"), "2024");
        assert_eq!(format_date(ms, "yyyy-MM-dd"), "2024-03-07");
    }

    #[test]
    fn compact_units() {
        assert_eq!(format_compact(1234.0), "1.2K");
        assert_eq!(format_compact(2_500_000.0), "2.5M");
        assert_eq!(format_compact(42.0), "42");
    }
}
