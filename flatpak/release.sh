#!/usr/bin/env bash
# Build csview, commit it to the signed Flatpak repo, and (re)write the
# .flatpakref / .flatpakrepo / index page next to it.
#
#   flatpak/release.sh [SITE_DIR]
#
# SITE_DIR defaults to ~/.local/share/csview-release/pages, a git worktree of
# this repo's `gh-pages` branch (created on first run), which GitHub Pages
# serves. CSVIEW_BASE_URL overrides the public URL (for local tests).
set -euo pipefail
cd "$(dirname "$0")/.."

APP_ID=io.github.rhgrieve.Csview
BRANCH=stable
SITE=${1:-${CSVIEW_SITE_DIR:-$HOME/.local/share/csview-release/pages}}
BASE_URL=${CSVIEW_BASE_URL:-https://rhgrieve.github.io/csview}
BASE_URL=${BASE_URL%/}
export GNUPGHOME=${CSVIEW_GNUPGHOME:-$HOME/.local/share/csview-release/gnupg}

KEY=$(gpg --list-secret-keys --with-colons 2>/dev/null | awk -F: '/^fpr/ {print $10; exit}')
[ -n "$KEY" ] || { echo "No signing key in $GNUPGHOME; run flatpak/make-key.sh" >&2; exit 1; }
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
grep -q "release version=\"$VERSION\"" data/$APP_ID.metainfo.xml ||
  { echo "Add a <release version=\"$VERSION\"> entry to the metainfo first" >&2; exit 1; }

# Default site: a worktree of the gh-pages branch, kept outside the source tree.
if [ -z "${1:-}${CSVIEW_SITE_DIR:-}" ] && [ ! -e "$SITE/.git" ]; then
  if git show-ref --verify --quiet refs/heads/gh-pages; then
    git worktree add "$SITE" gh-pages
  elif git show-ref --verify --quiet refs/remotes/origin/gh-pages; then
    git worktree add -b gh-pages "$SITE" origin/gh-pages
  else
    git worktree add --orphan -b gh-pages "$SITE"
  fi
fi
mkdir -p "$SITE"
flatpak-builder --user --force-clean --disable-rofiles-fuse \
  --state-dir=flatpak/.flatpak-builder \
  --default-branch=$BRANCH --subject="csview $VERSION" \
  --repo="$SITE/repo" --gpg-sign="$KEY" --gpg-homedir="$GNUPGHOME" \
  flatpak/build flatpak/$APP_ID.json

flatpak build-update-repo --gpg-sign="$KEY" --gpg-homedir="$GNUPGHOME" \
  --title="CSView" --default-branch=$BRANCH \
  --generate-static-deltas --prune --prune-depth=3 \
  "$SITE/repo"

GPGKEY=$(gpg --export "$KEY" | base64 -w0)
gpg --export --armor "$KEY" > "$SITE/csview.gpg"
touch "$SITE/.nojekyll"

cat > "$SITE/csview.flatpakref" <<REF
[Flatpak Ref]
Name=$APP_ID
Branch=$BRANCH
Title=CSView
Comment=View, search and edit CSV files
Url=$BASE_URL/repo/
SuggestRemoteName=csview
Homepage=$BASE_URL/
IsRuntime=false
RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
GPGKey=$GPGKEY
REF

cat > "$SITE/csview.flatpakrepo" <<REPO
[Flatpak Repo]
Title=CSView
Comment=Flatpak repository for CSView
Url=$BASE_URL/repo/
Homepage=$BASE_URL/
GPGKey=$GPGKEY
REPO

cat > "$SITE/index.html" <<HTML
<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CSView</title>
<style>
 body{font:16px/1.55 system-ui,sans-serif;max-width:40rem;margin:4rem auto;padding:0 1.25rem;color:#222;background:#fafafa}
 h1{margin:0 0 .25rem}p.sub{margin:0 0 2rem;color:#666}
 pre{background:#fff;border:1px solid #ddd;border-radius:10px;padding:.9rem 1rem;overflow-x:auto}
 a.btn{display:inline-block;background:#3584e4;color:#fff;border-radius:999px;padding:.55rem 1.3rem;text-decoration:none;font-weight:600}
 @media (prefers-color-scheme:dark){body{background:#1e1e1e;color:#eee}pre{background:#2a2a2a;border-color:#3a3a3a}p.sub{color:#aaa}}
</style></head><body>
<h1>CSView</h1>
<p class="sub">A fast, native viewer and editor for CSV files. Version $VERSION.</p>
<p><a class="btn" href="csview.flatpakref">Install</a></p>
<p>Or from a terminal:</p>
<pre>flatpak install --user $BASE_URL/csview.flatpakref</pre>
<p>Updates arrive with the rest of your apps:</p>
<pre>flatpak update</pre>
<p>Run it with <code>flatpak run $APP_ID</code>, or from your app launcher.</p>
</body></html>
HTML

echo "Built csview $VERSION ($(flatpak repo --info "$SITE/repo" >/dev/null 2>&1 && echo ok)) to $SITE"
echo "Next: commit and push the gh-pages branch from $SITE"
