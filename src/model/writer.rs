//! Saving a [`Store`] back to disk in its original dialect.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};

use super::store::{Store, Terminator};

/// Serialize rows in document order using the store's dialect.
pub fn to_bytes(store: &Store) -> Result<Vec<u8>> {
    let d = &store.dialect;
    let mut w = csv::WriterBuilder::new()
        .delimiter(d.delimiter)
        .terminator(match d.terminator {
            Terminator::CrLf => csv::Terminator::CRLF,
            Terminator::Lf => csv::Terminator::Any(b'\n'),
        })
        .flexible(true)
        .from_writer(Vec::new());
    if d.has_header {
        w.write_record(store.columns.iter().map(|c| c.name.as_str()))?;
    }
    for &id in store.order() {
        let row = store.row(id);
        // Rows keep their own width, so ragged files stay ragged.
        w.write_record((0..row.len().max(1)).map(|c| row.get(c).unwrap_or("")))?;
    }
    let text = w.into_inner().context("Could not serialize CSV")?;
    if d.encoding == encoding_rs::UTF_8 {
        let mut out = Vec::with_capacity(text.len() + 3);
        if d.bom {
            out.extend_from_slice(b"\xEF\xBB\xBF");
        }
        out.extend_from_slice(&text);
        Ok(out)
    } else {
        let s = String::from_utf8(text).expect("csv writer emits UTF-8 for UTF-8 input");
        let (bytes, _, lossy) = d.encoding.encode(&s);
        if lossy {
            anyhow::bail!(
                "Some characters can't be represented in {}; use Save As to save as UTF-8",
                d.encoding.name()
            );
        }
        Ok(bytes.into_owned())
    }
}

/// Atomically write the store to `path` (temp file in the same directory + rename).
pub fn save(store: &Store, path: &Path) -> Result<()> {
    let bytes = to_bytes(store)?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .context("Invalid file name")?
        .to_string_lossy();
    let tmp = dir.join(format!(".{name}.csview-{}", std::process::id()));
    let result = (|| -> Result<()> {
        let mut f = std::fs::File::create(&tmp)
            .with_context(|| format!("Could not write to {}", dir.display()))?;
        f.write_all(&bytes)?;
        if let Ok(meta) = std::fs::metadata(path) {
            f.set_permissions(meta.permissions())?;
        }
        f.sync_all()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::loader::{load_bytes, load_path};

    #[test]
    fn round_trips_unedited() {
        let inputs: [&[u8]; 4] = [
            b"name,age\nAda,36\n\"Smith, J\",\n",
            b"a;b\r\n1;\"x\"\"y\"\r\n",
            b"\xEF\xBB\xBFk\tv\nfoo\tbar\n",
            b"name;city\nJos\xe9;M\xfcnchen\n",
        ];
        for input in inputs {
            let s = load_bytes(input, |_| {}).unwrap();
            assert_eq!(
                to_bytes(&s).unwrap(),
                input,
                "{}",
                String::from_utf8_lossy(input)
            );
        }
    }

    #[test]
    fn saves_edits_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.csv");
        std::fs::write(&path, "a,b\n1,2\n3,4\n").unwrap();
        let mut s = load_path(&path, |_| {}).unwrap();
        s.set_cell(0, 1, "two, quoted");
        s.insert_new_rows(2, 1);
        s.remove_ids(&[1].into_iter().collect());
        save(&s, &path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "a,b\n1,\"two, quoted\"\n,\n"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn refuses_lossy_legacy_encoding() {
        let mut s = load_bytes(b"a;b\nJos\xe9;x\n", |_| {}).unwrap();
        s.set_cell(0, 1, "日本");
        assert!(to_bytes(&s).is_err());
    }
}
