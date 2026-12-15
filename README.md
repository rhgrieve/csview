# CSView

A native viewer and editor for CSV files, built with Rust, GTK 4 and libadwaita.

- **Fast with big files.** It loads and sorts a 1M-row × 12-column CSV (100 MB) in well under a second.
- **Reads most delimited files as-is.** It detects the delimiter (`,` `;` tab `|`), the encoding (UTF-8 or Windows-1252, with or without a BOM), the header row, and line endings.
- **Typed columns.** Each column is detected as integer, decimal, boolean, date, date-time or text. Numbers are right-aligned and sort as numbers; dates sort as dates.
- **Search, sort, filter.** Search covers all columns. Click a column header to sort it. Right-click a header to sort, filter, hide the column or open its statistics.
- **Links.** Web addresses (including bare domains like `cdc.gov/nchs`) and email addresses are shown as links, also when they're part of longer text. Ctrl+click opens the one under the pointer; Alt+Enter opens the active cell's link, or lets you pick when it has several.
- **Wrap text** (Alt+Z, or the main menu). Long values and multi-line cells wrap onto up to 8 lines, and rows grow to fit. The setting is remembered.
- **Column statistics** (F9). Shows count, empty and distinct values, sum, mean, median, min and max, the date range, and the most common values. The numbers cover only the rows currently in view, so they respect your search and filters.
- **Editing.**
  - Edit a cell with F2, Enter or a double-click.
  - Insert a row with Ctrl+Enter. Delete the selected rows with Delete.
  - Full undo/redo.
  - Saving keeps the original delimiter, line endings and encoding, and writes atomically.
- Follows the system light/dark preference, and the window adapts to narrow widths.

## Build and run

Requirements:
- GTK ≥ 4.12 and libadwaita ≥ 1.5. That covers Debian 13, Ubuntu 24.04+, Fedora 40+ and Arch.
- `glib-compile-resources`
- Rust (stable)

```sh
# Debian/Ubuntu
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev
# Fedora
sudo dnf install gcc pkgconf gtk4-devel libadwaita-devel
# Arch
sudo pacman -S base-devel gtk4 libadwaita
```

```sh
cargo run --release -- path/to/file.csv
./install.sh          # installs to ~/.local (binary, .desktop entry, icon)
```

### Flatpak

Users install from a `.flatpakref`. After that, `flatpak update` keeps CSView current:

```sh
flatpak install --user https://rhgrieve.github.io/csview/csview.flatpakref
```

The signed Flatpak repo lives on this repo's `gh-pages` branch, which GitHub Pages serves. The runtime (GNOME 51) comes from Flathub.

To release a new version:

1. Bump `version` in `Cargo.toml` and add a matching `<release>` to `data/io.github.rhgrieve.Csview.metainfo.xml`. Commit the change on `main`.
2. Run `flatpak/release.sh`. It builds in the Flatpak sandbox and commits the result to the signed repo in `~/.local/share/csview-release/pages`, a git worktree of `gh-pages` that the script creates on first run. It also rewrites `csview.flatpakref`, `csview.flatpakrepo` and `index.html`.
3. Commit in that worktree, then push both branches: `git push origin main gh-pages`.

The signing key lives in `~/.local/share/csview-release/gnupg`, created by `flatpak/make-key.sh`. Keep a backup: if the key is lost, every user has to reinstall.

The build needs a working bubblewrap sandbox, so it doesn't run inside an unprivileged LXC container. The manifest also lets cargo use the network during the build. That's fine for this self-hosted repo; Flathub would need vendored sources from `flatpak-cargo-generator`.

## Keyboard

| Action | Keys |
| --- | --- |
| Open / Save / Save As | Ctrl+O / Ctrl+S / Ctrl+Shift+S |
| Search | Ctrl+F (or just start typing) |
| Column statistics | F9 |
| Wrap text | Alt+Z |
| Open link | Ctrl+click, or Alt+Enter on the active cell |
| Move between cells | Arrow keys |
| Edit cell | F2, Enter, double-click (Tab moves to the next cell) |
| Insert row below | Ctrl+Enter |
| Delete selected rows | Delete |
| Copy cell / copy rows as TSV | Ctrl+C / Ctrl+Shift+C |
| Undo / Redo | Ctrl+Z / Ctrl+Shift+Z |
| All shortcuts | Ctrl+? |

## Layout

```
src/model/   Pure data layer, no GTK (unit-tested)
  store.rs     compact row arena + document order
  loader.rs    sniffing, decoding, header detection, parsing
  types.rs     column type inference, typed sort keys
  query.rs     search / filter / sort → view (rayon)
  stats.rs     column statistics
  history.rs   undo/redo
  writer.rs    dialect-preserving atomic save
  bench.rs     large-file timing harness (ignored test)
src/ui/      GTK / libadwaita
  window.rs    main window, actions, editing
  row_model.rs lazy gio::ListModel over the view
  stats_panel.rs, filter_dialog.rs, shortcuts.rs, format.rs
data/        style.css, icon, .desktop, metainfo (CSS and icon go into a gresource)
```

## Tests

```sh
cargo test
CSVIEW_BENCH=big.csv cargo test --release bench -- --ignored --nocapture
```
