# csview

A Rust GTK 4 + libadwaita viewer and editor for CSV files. Its remote is `git@github.com:rhgrieve/csview.git`. Source is on `main`; the signed Flatpak repo GitHub Pages serves is on the `gh-pages` branch.

## Commands

- `cargo build`, `cargo test`, `cargo clippy --all-targets`, `cargo fmt`
- Benchmark: `CSVIEW_BENCH=file.csv cargo test --release bench -- --ignored --nocapture`
- Headless screenshot (lab-workspace has no display): run the binary under `Xvfb` with `GSK_RENDERER=cairo GDK_BACKEND=x11`, drive it with `xdotool`, and capture with `import -window root`. Add `ADW_DEBUG_COLOR_SCHEME=prefer-dark` for dark mode.

## Flatpak releases

- `flatpak/release.sh` builds and signs the release and writes it into `~/.local/share/csview-release/pages`. That directory is a git worktree of the `gh-pages` branch, kept outside the source tree. Users install from `https://rhgrieve.github.io/csview/csview.flatpakref`. The signing key is in `~/.local/share/csview-release/gnupg`. Never commit it or copy it into this repo.
- On lab-workspace (unprivileged LXC), Flatpak's sandbox needs the user-approved shim: `export FLATPAK_BWRAP=~/.local/share/csview-release/bin/bwrap-lxc`. Only use it for CSView builds and tests here.
- To launch the installed Flatpak headless, run it under `dbus-run-session`. Files must be under `$HOME`, because `/tmp` is private inside the sandbox.

## Architecture rules

- `src/model/` must stay GTK-free and unit-tested. All parsing, querying, stats, undo and saving logic lives there.
- The grid uses `ui/row_model.rs`, a lazy `gio::ListModel` over a `Vec<u32>` view of row ids. Never use GTK's `SortListModel` or `FilterListModel`; they materialize every row and break 1M-row performance. Sorting from header clicks goes through `ColumnViewSorter` state, but `model::query` does the actual sort off-thread.
- Rows are addressed by stable ids in an append-only arena. `Store::order` is the document order, which is what gets saved; the view order only drives display.
- Heavy work (load, query, stats, save) runs in `gio::spawn_blocking` and carries a generation counter so stale results are dropped.
- The active cell is tracked manually (click gesture, selection changes, Left/Right capture). GTK cell focus isn't used. Bound cell widgets are kept in `Inner::bound` for highlighting and to anchor the editor popover.
- Minimum versions are GTK 4.12 and libadwaita 1.5 (crate features `v4_12` / `v1_5`). Don't use newer APIs without raising the gates and the README.
