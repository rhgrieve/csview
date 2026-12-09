//! Timing harness for large files (ignored by default):
//! `CSVIEW_BENCH=big.csv cargo test --release bench -- --ignored --nocapture`

use std::time::Instant;

use super::query::{self, ColumnFilter, FilterOp, Query, SortCol};
use super::{loader, stats};

#[test]
#[ignore]
fn bench_large_file() {
    let Ok(path) = std::env::var("CSVIEW_BENCH") else {
        eprintln!("set CSVIEW_BENCH to a CSV path");
        return;
    };
    let t = Instant::now();
    let store = loader::load_path(path.as_ref(), |_| {}).unwrap();
    println!(
        "load: {:?} ({} rows x {} cols)",
        t.elapsed(),
        store.n_rows(),
        store.n_cols()
    );
    for (i, c) in store.columns.iter().enumerate() {
        println!("  col {i}: {} = {:?}", c.name, c.ty);
    }

    let time = |label: &str, q: Query| {
        let t = Instant::now();
        let v = query::run(&store, &q);
        println!("{label}: {:?} -> {} rows", t.elapsed(), v.len());
        v
    };
    time(
        "search 'hopper'",
        Query {
            search: "hopper".into(),
            ..Default::default()
        },
    );
    time(
        "filter total >= 500",
        Query {
            filters: vec![ColumnFilter {
                col: 8,
                op: FilterOp::Range {
                    min: Some(500.0),
                    max: None,
                },
                label: String::new(),
            }],
            ..Default::default()
        },
    );
    time(
        "sort numeric (total desc)",
        Query {
            sort: Some((SortCol::Column(8), true)),
            ..Default::default()
        },
    );
    time(
        "sort date",
        Query {
            sort: Some((SortCol::Column(1), false)),
            ..Default::default()
        },
    );
    let all = time(
        "sort text (customer)",
        Query {
            sort: Some((SortCol::Column(2), false)),
            ..Default::default()
        },
    );

    for col in [4, 8] {
        let t = Instant::now();
        let st = stats::compute(&store, &all, col);
        println!(
            "stats col {col}: {:?} (distinct {})",
            t.elapsed(),
            st.distinct
        );
    }
}
