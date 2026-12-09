//! Column type inference and value parsing for typed sorting/filtering.

use chrono::{DateTime, NaiveDate, NaiveDateTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColType {
    Integer,
    Float,
    Bool,
    Date,
    DateTime,
    #[default]
    Text,
}

impl ColType {
    pub fn label(self) -> &'static str {
        match self {
            ColType::Integer => "Integer",
            ColType::Float => "Decimal",
            ColType::Bool => "Boolean",
            ColType::Date => "Date",
            ColType::DateTime => "Date & Time",
            ColType::Text => "Text",
        }
    }

    pub fn is_numeric(self) -> bool {
        matches!(self, ColType::Integer | ColType::Float)
    }

    /// Types whose values map onto an ordered number line (sortable/range-filterable).
    pub fn is_ordinal(self) -> bool {
        matches!(
            self,
            ColType::Integer | ColType::Float | ColType::Date | ColType::DateTime
        )
    }

    pub fn right_aligned(self) -> bool {
        self.is_numeric()
    }

    /// Parse a cell into an ordered key. `None` for empty or unparseable values.
    pub fn key(self, s: &str) -> Option<f64> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        match self {
            ColType::Integer | ColType::Float => parse_number(s),
            ColType::Date => {
                parse_date(s).map(|d| d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp() as f64)
            }
            ColType::DateTime => parse_datetime(s)
                .or_else(|| parse_date(s).map(|d| d.and_hms_opt(0, 0, 0).unwrap()))
                .map(|dt| dt.and_utc().timestamp_millis() as f64 / 1000.0),
            ColType::Bool => parse_bool(s).map(|b| b as u8 as f64),
            ColType::Text => None,
        }
    }
}

pub fn parse_number(s: &str) -> Option<f64> {
    let s = s.trim();
    // Reject "inf", "nan" and friends that f64::from_str accepts.
    if !s.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    if s.bytes()
        .any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E')
    {
        return None;
    }
    s.parse::<f64>().ok()
}

fn is_integer(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = match b.first() {
        Some(b'-') | Some(b'+') => &b[1..],
        _ => b,
    };
    !digits.is_empty() && digits.len() <= 18 && digits.iter().all(u8::is_ascii_digit)
}

pub fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "y" => Some(true),
        "false" | "no" | "n" => Some(false),
        _ => None,
    }
}

const DATE_FORMATS: &[&str] = &["%Y-%m-%d", "%Y/%m/%d", "%d.%m.%Y", "%m/%d/%Y", "%d %b %Y"];
const DATETIME_FORMATS: &[&str] = &[
    "%Y-%m-%dT%H:%M:%S%.f",
    "%Y-%m-%d %H:%M:%S%.f",
    "%Y-%m-%dT%H:%M",
    "%Y-%m-%d %H:%M",
    "%Y/%m/%d %H:%M:%S",
    "%m/%d/%Y %H:%M:%S",
    "%m/%d/%Y %H:%M",
];

pub fn parse_date(s: &str) -> Option<NaiveDate> {
    // Cheap pre-check: dates start with a digit and are short.
    let s = s.trim();
    if s.len() < 6 || s.len() > 12 || !s.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    DATE_FORMATS
        .iter()
        .find_map(|f| NaiveDate::parse_from_str(s, f).ok())
}

pub fn parse_datetime(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    if s.len() < 12 || s.len() > 40 || !s.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.naive_utc());
    }
    DATETIME_FORMATS
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
}

/// Does `s` fit type `t`? Empty strings fit everything.
pub fn fits(t: ColType, s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() {
        return true;
    }
    match t {
        ColType::Integer => is_integer(s),
        ColType::Float => parse_number(s).is_some(),
        ColType::Bool => parse_bool(s).is_some(),
        ColType::Date => parse_date(s).is_some(),
        ColType::DateTime => parse_datetime(s).is_some() || parse_date(s).is_some(),
        ColType::Text => true,
    }
}

/// Infer a column type from sample values. Columns with no non-empty values are Text.
pub fn infer<'a>(values: impl IntoIterator<Item = &'a str>) -> ColType {
    let mut cands = [
        ColType::Integer,
        ColType::Float,
        ColType::Bool,
        ColType::Date,
        ColType::DateTime,
    ]
    .to_vec();
    let mut seen = false;
    for v in values {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        seen = true;
        cands.retain(|&t| fits(t, v));
        if cands.is_empty() {
            return ColType::Text;
        }
    }
    if !seen {
        return ColType::Text;
    }
    // A column of only dates fits DateTime too; prefer the narrowest type.
    cands.first().copied().unwrap_or(ColType::Text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_types() {
        assert_eq!(infer(["1", "2", "-3", ""]), ColType::Integer);
        assert_eq!(infer(["1", "2.5", "1e3"]), ColType::Float);
        assert_eq!(infer(["true", "no", "Yes"]), ColType::Bool);
        assert_eq!(infer(["2024-01-02", "2023-12-31"]), ColType::Date);
        assert_eq!(
            infer(["2024-01-02T10:00:00Z", "2024-01-02 11:30:00"]),
            ColType::DateTime
        );
        assert_eq!(infer(["2024-01-02", "2024-01-02 11:30"]), ColType::DateTime);
        assert_eq!(infer(["1", "abc"]), ColType::Text);
        assert_eq!(infer(["inf", "nan"]), ColType::Text);
        assert_eq!(infer(["", ""]), ColType::Text);
    }

    #[test]
    fn keys_order_values() {
        let t = ColType::Date;
        assert!(t.key("2024-01-02").unwrap() > t.key("2023-12-31").unwrap());
        assert_eq!(ColType::Float.key("  "), None);
        assert_eq!(ColType::Integer.key("10"), Some(10.0));
    }
}
