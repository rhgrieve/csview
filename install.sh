#!/bin/sh
# Build and install csview for the current user (~/.local).
set -eu
cd "$(dirname "$0")"
cargo build --release --locked
PREFIX="${PREFIX:-$HOME/.local}"
install -Dm755 target/release/csview "$PREFIX/bin/csview"
install -Dm644 data/io.github.rhgrieve.Csview.desktop "$PREFIX/share/applications/io.github.rhgrieve.Csview.desktop"
install -Dm644 data/io.github.rhgrieve.Csview.metainfo.xml "$PREFIX/share/metainfo/io.github.rhgrieve.Csview.metainfo.xml"
install -Dm644 data/icons/hicolor/scalable/apps/io.github.rhgrieve.Csview.svg "$PREFIX/share/icons/hicolor/scalable/apps/io.github.rhgrieve.Csview.svg"
update-desktop-database "$PREFIX/share/applications" 2>/dev/null || true
gtk-update-icon-cache -f -t "$PREFIX/share/icons/hicolor" 2>/dev/null || true
echo "Installed csview to $PREFIX/bin"
