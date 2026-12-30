#!/bin/sh
# Adds a Flatpak bundle to the repository served at flatpak.intelicraft.dev
# and lays out the site to deploy to GitHub Pages:
#
#   packaging/flatpak/update-repo.sh BUNDLE SITE_DIR
#
# Needs flatpak, ostree, curl and gpg, with the signing key imported into
# $GNUPGHOME and its id in $GPG_KEY_ID. The live repository is the only
# copy: its refs (both branches, a few commits deep) are mirrored first, the
# bundle is imported and signed, then summary and static deltas are rebuilt.
set -eu

bundle=$1
site=$2
url=${FLATPAK_REPO_URL:-https://flatpak.intelicraft.dev}
here=$(dirname "$0")
repo=$site/repo
depth=3

mkdir -p "$site"
ostree init --repo="$repo" --mode=archive-z2

if curl -fsS -o /dev/null "$url/repo/config"; then
    ostree remote add --repo="$repo" --gpg-import="$here/intelicraft.gpg" live "$url/repo/"
    for ref in $(ostree remote refs --repo="$repo" live | sed 's/^live://'); do
        echo "mirroring $ref"
        ostree pull --repo="$repo" --mirror --depth="$depth" live "$ref"
    done
    ostree remote delete --repo="$repo" live
else
    echo "no live repository at $url: starting a new one"
fi

flatpak build-import-bundle --gpg-sign="$GPG_KEY_ID" --gpg-homedir="$GNUPGHOME" "$repo" "$bundle"
flatpak build-update-repo --gpg-sign="$GPG_KEY_ID" --gpg-homedir="$GNUPGHOME" \
    --title=Intelicraft --default-branch=stable \
    --generate-static-deltas --prune --prune-depth="$depth" "$repo"

key=$(base64 -w0 "$here/intelicraft.gpg")
for template in "$here"/site/*.in; do
    sed "s|@GPGKEY@|$key|" "$template" > "$site/$(basename "$template" .in)"
done
cp "$here/site/index.html" "$site/"
cp "$here/../linux/icons/dev.intelicraft.Intelicraft.svg" "$site/icon.svg"
echo flatpak.intelicraft.dev > "$site/CNAME"
# GitHub Pages must not run Jekyll over the repository.
touch "$site/.nojekyll"
ostree refs --repo="$repo"
