//! Reading delimited text files into a [`Store`].

use std::borrow::Cow;
use std::path::Path;

use anyhow::{Context, Result};

use super::store::{ColumnMeta, Dialect, Row, Store, Terminator};
use super::types::{self, ColType};

const SNIFF_BYTES: usize = 64 * 1024;
const TYPE_SAMPLE: usize = 10_000;
const CANDIDATES: [u8; 4] = *b",\t;|";

/// Guess the delimiter by looking for the candidate whose per-line count is most
/// consistent (ignoring delimiters inside quotes).
pub fn sniff_delimiter(sample: &str) -> u8 {
    let lines: Vec<&str> = sample.lines().take(50).filter(|l| !l.is_empty()).collect();
    // Drop the last line: it may be cut off mid-record.
    let lines = if lines.len() > 2 {
        &lines[..lines.len() - 1]
    } else {
        &lines[..]
    };
    let mut best = (b',', 0usize, 0usize); // (delimiter, consistent lines, count)
    for &d in &CANDIDATES {
        let counts: Vec<usize> = lines.iter().map(|l| count_unquoted(l, d)).collect();
        let Some(mode) = mode(&counts) else { continue };
        if mode == 0 {
            continue;
        }
        let consistent = counts.iter().filter(|&&c| c == mode).count();
        if (consistent, mode) > (best.1, best.2) {
            best = (d, consistent, mode);
        }
    }
    best.0
}

fn count_unquoted(line: &str, d: u8) -> usize {
    let mut in_q = false;
    let mut n = 0;
    for &b in line.as_bytes() {
        if b == b'"' {
            in_q = !in_q;
        } else if b == d && !in_q {
            n += 1;
        }
    }
    n
}

fn mode(v: &[usize]) -> Option<usize> {
    let mut sorted = v.to_vec();
    sorted.sort_unstable();
    let mut best: Option<(usize, usize)> = None;
    for chunk in sorted.chunk_by(|a, b| a == b) {
        if best.is_none_or(|(_, n)| chunk.len() > n) {
            best = Some((chunk[0], chunk.len()));
        }
    }
    best.map(|(v, _)| v)
}

/// Decode bytes as UTF-8 (BOM stripped) or fall back to Windows-1252.
pub fn decode(bytes: &[u8]) -> (Cow<'_, str>, &'static encoding_rs::Encoding, bool) {
    let (body, bom) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (rest, true),
        None => (bytes, false),
    };
    match std::str::from_utf8(body) {
        Ok(s) => (Cow::Borrowed(s), encoding_rs::UTF_8, bom),
        Err(_) => {
            let (s, _, _) = encoding_rs::WINDOWS_1252.decode(body);
            (s, encoding_rs::WINDOWS_1252, false)
        }
    }
}

/// Heuristic header detection: the first row is a header unless, in typed
/// columns, its values fit the column type as well as the data does.
fn detect_header(first: &Row, types: &[ColType]) -> bool {
    let mut header_votes = 0;
    let mut data_votes = 0;
    for (i, &t) in types.iter().enumerate() {
        if t == ColType::Text {
            continue;
        }
        let v = first.get(i).unwrap_or("").trim();
        if v.is_empty() {
            continue;
        }
        if types::fits(t, v) {
            data_votes += 1;
        } else {
            header_votes += 1;
        }
    }
    header_votes >= data_votes
}

pub fn load_path(path: &Path, progress: impl FnMut(f64)) -> Result<Store> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Could not read {}", path.display()))?;
    let mut store = load_bytes(&bytes, progress)?;
    store.path = Some(path.to_path_buf());
    Ok(store)
}

pub fn load_bytes(bytes: &[u8], mut progress: impl FnMut(f64)) -> Result<Store> {
    let (text, encoding, bom) = decode(bytes);
    let sample = &text[..floor_char_boundary(&text, SNIFF_BYTES)];
    let delimiter = sniff_delimiter(sample);
    let terminator = if sample.contains("\r\n") {
        Terminator::CrLf
    } else {
        Terminator::Lf
    };

    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());

    let total = text.len().max(1) as f64;
    let mut rows = Vec::new();
    let mut rec = csv::StringRecord::new();
    let mut width = 0;
    while rdr.read_record(&mut rec).context("Malformed CSV")? {
        // Skip fully blank lines (a single empty field).
        if rec.len() == 1 && rec[0].is_empty() {
            continue;
        }
        width = width.max(rec.len());
        rows.push(Row::from_record(&rec));
        if rows.len() % 16_384 == 0 {
            progress(rdr.position().byte() as f64 / total);
        }
    }
    progress(1.0);

    if rows.is_empty() {
        anyhow::bail!("The file is empty");
    }

    let sample_types = |rows: &[Row]| -> Vec<ColType> {
        (0..width)
            .map(|c| {
                types::infer(
                    rows.iter()
                        .take(TYPE_SAMPLE)
                        .map(|r| r.get(c).unwrap_or("")),
                )
            })
            .collect()
    };
    let has_header = rows.len() == 1 || detect_header(&rows[0], &sample_types(&rows[1..]));

    let header_row = if has_header {
        Some(rows.remove(0))
    } else {
        None
    };
    let types = sample_types(&rows);
    let columns = (0..width)
        .map(|c| {
            let name = header_row
                .as_ref()
                .and_then(|h| h.get(c))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Column {}", c + 1));
            ColumnMeta { name, ty: types[c] }
        })
        .collect();

    let dialect = Dialect {
        delimiter,
        terminator,
        has_header,
        encoding,
        bom,
    };
    Ok(Store::new(columns, rows, dialect))
}

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(s: &[u8]) -> Store {
        load_bytes(s, |_| {}).unwrap()
    }

    #[test]
    fn sniffs_delimiters() {
        assert_eq!(sniff_delimiter("a,b,c\n1,2,3\n4,5,6\n"), b',');
        assert_eq!(sniff_delimiter("a;b;c\n1,5;2;3\n4;5;6\n"), b';');
        assert_eq!(sniff_delimiter("a\tb\n\"x,y\"\t2\n3\t4\n"), b'\t');
        assert_eq!(sniff_delimiter("a|b\n1|2\n"), b'|');
        assert_eq!(sniff_delimiter("single\nvalue\n"), b',');
    }

    #[test]
    fn loads_with_header_and_types() {
        let s = load(b"name,age,joined\nAda,36,2024-01-02\nBob,,2023-05-06\n");
        assert!(s.dialect.has_header);
        assert_eq!(s.n_rows(), 2);
        assert_eq!(s.columns[0].name, "name");
        assert_eq!(s.columns[1].ty, ColType::Integer);
        assert_eq!(s.columns[2].ty, ColType::Date);
        assert_eq!(s.cell(1, 0), "Bob");
    }

    #[test]
    fn detects_missing_header() {
        let s = load(b"1,2.5\n2,3.5\n3,4.5\n");
        assert!(!s.dialect.has_header);
        assert_eq!(s.n_rows(), 3);
        assert_eq!(s.columns[0].name, "Column 1");
    }

    #[test]
    fn handles_quotes_bom_crlf_ragged_latin1() {
        let s = load(b"\xEF\xBB\xBFa,b\r\n\"x, \"\"y\"\"\",\"multi\r\nline\"\r\n1,2,3\r\n");
        assert!(s.dialect.bom);
        assert_eq!(s.dialect.terminator, Terminator::CrLf);
        assert_eq!(s.cell(0, 0), "x, \"y\"");
        assert_eq!(s.cell(0, 1), "multi\r\nline");
        assert_eq!(s.n_cols(), 3);
        assert_eq!(s.columns[2].name, "Column 3");

        let s = load(b"name;city\nJos\xe9;M\xfcnchen\n");
        assert_eq!(s.dialect.encoding, encoding_rs::WINDOWS_1252);
        assert_eq!(s.cell(0, 1), "München");
    }

    #[test]
    fn loads_fixtures() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let s = load_path(&path, |_| {}).unwrap();
            assert!(s.n_rows() > 0, "{}", path.display());
            assert!(s.n_cols() > 1, "{}", path.display());
        }
    }
}
