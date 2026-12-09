//! In-memory table storage.
//!
//! Rows live in an append-only arena addressed by a stable row id (`u32`).
//! `order` holds the document order of live row ids; deleting a row removes its
//! id from `order` (the arena slot stays, so undo can restore it cheaply).

use std::collections::HashSet;
use std::path::PathBuf;

use super::types::ColType;

/// A compact row: all fields concatenated into one string plus end offsets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    data: Box<str>,
    ends: Box<[u32]>,
}

impl Row {
    pub fn from_fields<S: AsRef<str>>(fields: impl IntoIterator<Item = S>) -> Row {
        let mut data = String::new();
        let mut ends = Vec::new();
        for f in fields {
            data.push_str(f.as_ref());
            ends.push(data.len() as u32);
        }
        Row {
            data: data.into_boxed_str(),
            ends: ends.into_boxed_slice(),
        }
    }

    pub fn from_record(rec: &csv::StringRecord) -> Row {
        let mut ends = Vec::with_capacity(rec.len());
        let mut end = 0u32;
        for f in rec.iter() {
            end += f.len() as u32;
            ends.push(end);
        }
        Row {
            data: rec.as_slice().into(),
            ends: ends.into_boxed_slice(),
        }
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn get(&self, i: usize) -> Option<&str> {
        let end = *self.ends.get(i)? as usize;
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        Some(&self.data[start..end])
    }

    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        (0..self.len()).map(move |i| self.get(i).unwrap())
    }

    /// A copy of this row with field `col` replaced (padding with empty fields if needed).
    pub fn with_field(&self, col: usize, value: &str) -> Row {
        let n = self.len().max(col + 1);
        Row::from_fields((0..n).map(|i| {
            if i == col {
                value
            } else {
                self.get(i).unwrap_or("")
            }
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminator {
    Lf,
    CrLf,
}

/// How the file was written, so saving round-trips it.
#[derive(Clone, Debug)]
pub struct Dialect {
    pub delimiter: u8,
    pub terminator: Terminator,
    pub has_header: bool,
    pub encoding: &'static encoding_rs::Encoding,
    pub bom: bool,
}

impl Default for Dialect {
    fn default() -> Self {
        Dialect {
            delimiter: b',',
            terminator: Terminator::Lf,
            has_header: true,
            encoding: encoding_rs::UTF_8,
            bom: false,
        }
    }
}

impl Dialect {
    pub fn describe(&self) -> String {
        let delim = match self.delimiter {
            b',' => "Comma",
            b';' => "Semicolon",
            b'\t' => "Tab",
            b'|' => "Pipe",
            _ => "Custom",
        };
        format!("{delim}-separated · {}", self.encoding.name())
    }
}

#[derive(Clone, Debug)]
pub struct ColumnMeta {
    pub name: String,
    pub ty: ColType,
}

#[derive(Default)]
pub struct Store {
    rows: Vec<Row>,
    order: Vec<u32>,
    pub columns: Vec<ColumnMeta>,
    pub dialect: Dialect,
    pub path: Option<PathBuf>,
    /// Number of rows that came from the file; ids at or above this were inserted.
    pub loaded_rows: u32,
    /// Cells changed since the last save (highlighted in the grid).
    pub edited: HashSet<(u32, u32)>,
}

impl Store {
    pub fn new(columns: Vec<ColumnMeta>, rows: Vec<Row>, dialect: Dialect) -> Store {
        let n = rows.len() as u32;
        Store {
            order: (0..n).collect(),
            loaded_rows: n,
            rows,
            columns,
            dialect,
            path: None,
            edited: HashSet::new(),
        }
    }

    pub fn n_cols(&self) -> usize {
        self.columns.len()
    }

    /// Number of live rows.
    pub fn n_rows(&self) -> usize {
        self.order.len()
    }

    /// Live row ids in document order.
    pub fn order(&self) -> &[u32] {
        &self.order
    }

    pub fn cell(&self, id: u32, col: usize) -> &str {
        self.rows
            .get(id as usize)
            .and_then(|r| r.get(col))
            .unwrap_or("")
    }

    pub fn row(&self, id: u32) -> &Row {
        &self.rows[id as usize]
    }

    pub fn is_edited(&self, id: u32, col: usize) -> bool {
        !self.edited.is_empty() && self.edited.contains(&(id, col as u32))
    }

    /// Replace a cell value; returns the previous value.
    pub fn set_cell(&mut self, id: u32, col: usize, value: &str) -> String {
        let row = &mut self.rows[id as usize];
        let old = row.get(col).unwrap_or("").to_string();
        *row = row.with_field(col, value);
        self.edited.insert((id, col as u32));
        old
    }

    /// Append new empty rows to the arena and splice them into document order at `pos`.
    pub fn insert_new_rows(&mut self, pos: usize, count: usize) -> Vec<u32> {
        let empty = Row::from_fields(std::iter::repeat_n("", self.n_cols()));
        let first = self.rows.len() as u32;
        self.rows.extend(std::iter::repeat_n(empty, count));
        let ids: Vec<u32> = (first..first + count as u32).collect();
        self.insert_ids(pos, &ids);
        ids
    }

    /// Splice existing arena ids into document order at `pos`.
    pub fn insert_ids(&mut self, pos: usize, ids: &[u32]) {
        let pos = pos.min(self.order.len());
        self.order.splice(pos..pos, ids.iter().copied());
    }

    /// Remove ids from document order. Returns `(doc_position, id)` pairs in ascending
    /// position order, suitable for restoring with [`Store::restore`].
    pub fn remove_ids(&mut self, ids: &HashSet<u32>) -> Vec<(usize, u32)> {
        let mut removed = Vec::with_capacity(ids.len());
        let mut kept = Vec::with_capacity(self.order.len().saturating_sub(ids.len()));
        for (pos, &id) in self.order.iter().enumerate() {
            if ids.contains(&id) {
                removed.push((pos, id));
            } else {
                kept.push(id);
            }
        }
        self.order = kept;
        removed
    }

    /// Undo a [`Store::remove_ids`].
    pub fn restore(&mut self, removed: &[(usize, u32)]) {
        for &(pos, id) in removed {
            let pos = pos.min(self.order.len());
            self.order.insert(pos, id);
        }
    }

    /// Position of `id` in document order.
    pub fn position_of(&self, id: u32) -> Option<usize> {
        self.order.iter().position(|&x| x == id)
    }

    pub fn mark_saved(&mut self) {
        self.edited.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let cols = vec![
            ColumnMeta {
                name: "a".into(),
                ty: ColType::Text,
            },
            ColumnMeta {
                name: "b".into(),
                ty: ColType::Text,
            },
        ];
        let rows = (0..5)
            .map(|i| Row::from_fields([format!("a{i}"), format!("b{i}")]))
            .collect();
        Store::new(cols, rows, Dialect::default())
    }

    #[test]
    fn row_fields() {
        let r = Row::from_fields(["x", "", "yz"]);
        assert_eq!(r.iter().collect::<Vec<_>>(), ["x", "", "yz"]);
        let r2 = r.with_field(4, "q");
        assert_eq!(r2.iter().collect::<Vec<_>>(), ["x", "", "yz", "", "q"]);
    }

    #[test]
    fn edit_remove_restore() {
        let mut s = store();
        assert_eq!(s.set_cell(2, 1, "new"), "b2");
        assert_eq!(s.cell(2, 1), "new");
        assert!(s.is_edited(2, 1));
        let removed = s.remove_ids(&[1, 3].into_iter().collect());
        assert_eq!(s.order(), &[0, 2, 4]);
        s.restore(&removed);
        assert_eq!(s.order(), &[0, 1, 2, 3, 4]);
        let ids = s.insert_new_rows(1, 2);
        assert_eq!(ids, [5, 6]);
        assert_eq!(s.order(), &[0, 5, 6, 1, 2, 3, 4]);
        assert_eq!(s.cell(5, 0), "");
    }
}
