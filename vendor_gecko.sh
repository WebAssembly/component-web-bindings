#!/usr/bin/env bash

# Downloads Gecko's WebIDL (dom/webidl) at a pinned revision into webidl/gecko.
# This is used by the gecko-infallible tool to produce INFALLIBLE_APIS.json.

set -euo pipefail

GECKO_REPO=https://github.com/mozilla-firefox/firefox.git
GECKO_REV=502de4428829783d636b92c76b856cb51246b84b
DEST=webidl/gecko

cd "$(dirname "$0")"
root=$(pwd)

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

git -C "$tmp" init -q
git -C "$tmp" remote add origin "$GECKO_REPO"
git -C "$tmp" sparse-checkout set --no-cone 'dom/webidl/*.webidl'
git -C "$tmp" fetch -q --depth 1 --filter=blob:none origin "$GECKO_REV"
git -C "$tmp" checkout -q FETCH_HEAD

rm -rf "$root/$DEST"
mkdir -p "$root/$DEST"
cp "$tmp"/dom/webidl/*.webidl "$root/$DEST/"
echo "$GECKO_REV" > "$root/$DEST/REVISION"

echo "Downloaded to $DEST"
