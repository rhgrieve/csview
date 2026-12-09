//! Per-column summary statistics over the rows currently in view.

use std::collections::HashMap;

use super::store::Store;
use super::types::ColType;

const DISTINCT_CAP: usize = 100_000;
const TOP_N: usize = 6;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NumStats {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub median: f64,
    pub sum: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ColumnStats {
    pub name: String,
    pub ty: ColType,
    pub rows: usize,
    pub empty: usize,
    pub distinct: usize,
    /// True if `distinct` hit the cap and is a lower bound.
    pub distinct_capped: bool,
    pub numeric: Option<NumStats>,
    /// Earliest and latest values for date columns, as written in the file.
    pub range: Option<(String, String)>,
    pub min_len: usize,
    pub max_len: usize,
    pub top: Vec<(String, usize)>,
}

pub fn compute(store: &Store, view: &[u32], col: usize) -> ColumnStats {
    let meta = &store.columns[col];
    let ty = meta.ty;
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut capped = false;
    let mut empty = 0;
    let mut nums = Vec::new();
    // (key, original text) of the earliest and latest values.
    type Extreme<'a> = (f64, &'a str);
    let mut range: Option<(Extreme, Extreme)> = None;
    let (mut min_len, mut max_len) = (usize::MAX, 0);

    for &id in view {
        let v = store.cell(id, col).trim();
        if v.is_empty() {
            empty += 1;
            continue;
        }
        let len = v.chars().count();
        min_len = min_len.min(len);
        max_len = max_len.max(len);
        if let Some(n) = counts.get_mut(v) {
            *n += 1;
        } else if counts.len() < DISTINCT_CAP {
            counts.insert(v, 1);
        } else {
            capped = true;
        }
        if ty.is_numeric() {
            if let Some(k) = ty.key(v) {
                nums.push(k);
            }
        } else if matches!(ty, ColType::Date | ColType::DateTime)
            && let Some(k) = ty.key(v)
        {
            range = Some(match range {
                None => ((k, v), (k, v)),
                Some((lo, hi)) => (
                    if k < lo.0 { (k, v) } else { lo },
                    if k > hi.0 { (k, v) } else { hi },
                ),
            });
        }
    }

    let numeric = (!nums.is_empty()).then(|| {
        let sum: f64 = nums.iter().sum();
        let n = nums.len();
        let mid = n / 2;
        let (_, &mut m, _) = nums.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
        let median = if n % 2 == 1 {
            m
        } else {
            let lower = nums[..mid].iter().copied().fold(f64::MIN, f64::max);
            (lower + m) / 2.0
        };
        NumStats {
            min: nums.iter().copied().fold(f64::MAX, f64::min),
            max: nums.iter().copied().fold(f64::MIN, f64::max),
            mean: sum / n as f64,
            median,
            sum,
        }
    });

    let distinct = counts.len();
    let mut top: Vec<(&str, usize)> = counts.into_iter().collect();
    // Highest count first, ties alphabetical for stable output.
    let k = TOP_N.min(top.len());
    if k > 0 {
        top.select_nth_unstable_by(k - 1, |a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        top.truncate(k);
        top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    }

    ColumnStats {
        name: meta.name.clone(),
        ty,
        rows: view.len(),
        empty,
        distinct,
        distinct_capped: capped,
        numeric,
        range: range.map(|(lo, hi)| (lo.1.to_string(), hi.1.to_string())),
        min_len: if min_len == usize::MAX { 0 } else { min_len },
        max_len,
        top: top.into_iter().map(|(s, n)| (s.to_string(), n)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::loader::load_bytes;

    #[test]
    fn numeric_and_top() {
        let s = load_bytes(b"x,y\n1,a\n2,b\n3,a\n4,\n,a\n", |_| {}).unwrap();
        let v = s.order().to_vec();
        let st = compute(&s, &v, 0);
        assert_eq!(st.rows, 5);
        assert_eq!(st.empty, 1);
        assert_eq!(st.distinct, 4);
        let n = st.numeric.unwrap();
        assert_eq!(
            (n.min, n.max, n.mean, n.median, n.sum),
            (1.0, 4.0, 2.5, 2.5, 10.0)
        );

        let st = compute(&s, &v, 1);
        assert_eq!(st.top, vec![("a".to_string(), 3), ("b".to_string(), 1)]);
        assert!(st.numeric.is_none());
    }

    #[test]
    fn date_range_and_odd_median() {
        let s = load_bytes(b"d,n\n2024-05-01,5\n2023-01-09,1\n2025-02-03,3\n", |_| {}).unwrap();
        let v = s.order().to_vec();
        let st = compute(&s, &v, 0);
        assert_eq!(st.range, Some(("2023-01-09".into(), "2025-02-03".into())));
        assert_eq!(compute(&s, &v, 1).numeric.unwrap().median, 3.0);
    }
}
