#!/usr/bin/env bash
# Create the dedicated, passphrase-less GPG key that signs the CSView Flatpak repo.
# It lives outside the git repo; back up $GNUPGHOME — losing it means users must
# re-add the remote with a new key.
set -euo pipefail
export GNUPGHOME=${CSVIEW_GNUPGHOME:-$HOME/.local/share/csview-release/gnupg}
mkdir -p "$GNUPGHOME"; chmod 700 "$GNUPGHOME"
if gpg --list-secret-keys --with-colons 2>/dev/null | grep -q '^sec'; then
  echo "A signing key already exists in $GNUPGHOME"; exit 0
fi
gpg --batch --pinentry-mode loopback --passphrase '' \
  --quick-gen-key "CSView Flatpak Repo Signing" rsa4096 sign never
gpg --list-secret-keys --keyid-format long
