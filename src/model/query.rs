//! Search, filter and sort: turns a [`Store`] plus a [`Query`] into a view
//! (a list of row ids in display order).

use std::cmp::Ordering;

use rayon::prelude::*;

use super::store::Store;
use super::types::ColType;

#[derive(Clone, Debug, PartialEq)]
pub enum FilterOp {
    Contains(String),
    Equals(String),
    Empty,
    NotEmpty,
    /// Inclusive range on the column's ordered key (numbers, dates).
    Range {
        min: Option<f64>,
        max: Option<f64>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColumnFilter {
    pub col: usize,
    pub op: FilterOp,
    /// Human-readable summary for the filter chip, e.g. "price ≥ 10".
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortCol {
    /// Document order (the "#" gutter column).
    Document,
    Column(usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub search: String,
    pub filters: Vec<ColumnFilter>,
    pub sort: Option<(SortCol, bool)>, // (column, descending)
}

impl Query {
    pub fn is_filtering(&self) -> bool {
        !self.search.trim().is_empty() || !self.filters.is_empty()
    }
}

/// Case-insensitive substring test. `needle` must already be lowercase.
pub fn contains_ci(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if hay.is_ascii() && needle.is_ascii() {
        let (h, n) = (hay.as_bytes(), needle.as_bytes());
        return h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    hay.to_lowercase().contains(needle)
}

/// Normalised compiled filter for fast evaluation.
enum Compiled {
    Contains(usize, String),
    Equals(usize, String),
    Empty(usize),
    NotEmpty(usize),
    Range(usize, ColType, Option<f64>, Option<f64>),
}

impl Compiled {
    fn new(store: &Store, f: &ColumnFilter) -> Compiled {
        let c = f.col;
        match &f.op {
            FilterOp::Contains(s) => Compiled::Contains(c, s.to_lowercase()),
            FilterOp::Equals(s) => Compiled::Equals(c, s.trim().to_lowercase()),
            FilterOp::Empty => Compiled::Empty(c),
            FilterOp::NotEmpty => Compiled::NotEmpty(c),
            FilterOp::Range { min, max } => Compiled::Range(c, store.columns[c].ty, *min, *max),
        }
    }

    fn matches(&self, store: &Store, id: u32) -> bool {
        match self {
            Compiled::Contains(c, s) => contains_ci(store.cell(id, *c), s),
            Compiled::Equals(c, s) => {
                let v = store.cell(id, *c).trim();
                v.len() == s.len() && v.to_lowercase() == *s
            }
            Compiled::Empty(c) => store.cell(id, *c).trim().is_empty(),
            Compiled::NotEmpty(c) => !store.cell(id, *c).trim().is_empty(),
            Compiled::Range(c, ty, min, max) => match ty.key(store.cell(id, *c)) {
                Some(k) => min.is_none_or(|m| k >= m) && max.is_none_or(|m| k <= m),
                None => false,
            },
        }
    }
}

pub fn run(store: &Store, q: &Query) -> Vec<u32> {
    let mut view: Vec<u32> = if q.is_filtering() {
        let needle = q.search.trim().to_lowercase();
        let filters: Vec<Compiled> = q.filters.iter().map(|f| Compiled::new(store, f)).collect();
        let n_cols = store.n_cols();
        store
            .order()
            .par_iter()
            .copied()
            .filter(|&id| {
                filters.iter().all(|f| f.matches(store, id))
                    && (needle.is_empty()
                        || (0..n_cols).any(|c| contains_ci(store.cell(id, c), &needle)))
            })
            .collect()
    } else {
        store.order().to_vec()
    };
    if let Some((col, desc)) = q.sort {
        sort(store, &mut view, col, desc);
    }
    view
}

/// Stable sort. Empty/unparseable values always sort last, in either direction.
pub fn sort(store: &Store, view: &mut Vec<u32>, col: SortCol, desc: bool) {
    let col = match col {
        SortCol::Document => {
            // `view` was built from document order; reversing is enough.
            if desc {
                view.reverse();
            }
            return;
        }
        SortCol::Column(c) => c,
    };
    let ty = store.columns[col].ty;
    if ty.is_ordinal() || ty == ColType::Bool {
        let mut keyed: Vec<(Option<f64>, u32)> = view
            .par_iter()
            .map(|&id| (ty.key(store.cell(id, col)), id))
            .collect();
        keyed.par_sort_by(|a, b| match (a.0, b.0) {
            (Some(x), Some(y)) => {
                let o = x.partial_cmp(&y).unwrap_or(Ordering::Equal);
                if desc { o.reverse() } else { o }
            }
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        });
        *view = keyed.into_iter().map(|(_, id)| id).collect();
    } else {
        view.par_sort_by(|&a, &b| {
            let (x, y) = (store.cell(a, col).trim(), store.cell(b, col).trim());
            match (x.is_empty(), y.is_empty()) {
                (false, true) => return Ordering::Less,
                (true, false) => return Ordering::Greater,
                (true, true) => return Ordering::Equal,
                _ => {}
            }
            let o = cmp_text(x, y);
            if desc { o.reverse() } else { o }
        });
    }
}

/// Case-insensitive comparison, falling back to byte order for ties.
fn cmp_text(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        let o = a
            .bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.bytes().map(|c| c.to_ascii_lowercase()));
        return o.then_with(|| a.cmp(b));
    }
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
        .then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::loader::load_bytes;

    fn store() -> Store {
        load_bytes(
            b"name,price,when\nbanana,10,2024-03-01\nApple,9.5,2023-01-01\ncherry,,2025-01-01\napple,100,\n",
            |_| {},
        )
        .unwrap()
    }

    fn names(s: &Store, v: &[u32]) -> Vec<String> {
        v.iter().map(|&id| s.cell(id, 0).to_string()).collect()
    }

    #[test]
    fn sorts_numbers_text_dates() {
        let s = store();
        let q = |col, desc| Query {
            sort: Some((SortCol::Column(col), desc)),
            ..Default::default()
        };
        assert_eq!(
            names(&s, &run(&s, &q(1, false))),
            ["Apple", "banana", "apple", "cherry"]
        );
        assert_eq!(
            names(&s, &run(&s, &q(1, true))),
            ["apple", "banana", "Apple", "cherry"]
        );
        assert_eq!(
            names(&s, &run(&s, &q(0, false))),
            ["Apple", "apple", "banana", "cherry"]
        );
        assert_eq!(
            names(&s, &run(&s, &q(2, true))),
            ["cherry", "banana", "Apple", "apple"]
        );
        let doc_desc = Query {
            sort: Some((SortCol::Document, true)),
            ..Default::default()
        };
        assert_eq!(
            names(&s, &run(&s, &doc_desc)),
            ["apple", "cherry", "Apple", "banana"]
        );
    }

    #[test]
    fn searches_and_filters() {
        let s = store();
        let q = Query {
            search: "APP".into(),
            ..Default::default()
        };
        assert_eq!(names(&s, &run(&s, &q)), ["Apple", "apple"]);
        let f = |op| Query {
            filters: vec![ColumnFilter {
                col: 1,
                op,
                label: String::new(),
            }],
            ..Default::default()
        };
        assert_eq!(
            names(
                &s,
                &run(
                    &s,
                    &f(FilterOp::Range {
                        min: Some(9.6),
                        max: None
                    })
                )
            ),
            ["banana", "apple"]
        );
        assert_eq!(names(&s, &run(&s, &f(FilterOp::Empty))), ["cherry"]);
        assert_eq!(
            names(&s, &run(&s, &f(FilterOp::Equals("9.5".into())))),
            ["Apple"]
        );
    }

    #[test]
    fn contains_ci_unicode() {
        assert!(contains_ci("Straße MÜNCHEN", "münchen"));
        assert!(!contains_ci("abc", "abcd"));
    }
}
