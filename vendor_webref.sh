#!/bin/bash
set -euo pipefail

OUT=webidl/webref
WEBREF_VERSION=3.86.0

cd "$(dirname "$0")"

rm -rf "$OUT"
mkdir -p "$OUT"

curl -sSfL "https://registry.npmjs.org/@webref/idl/-/idl-$WEBREF_VERSION.tgz" \
  | tar xz -C "$OUT" --strip-components=1 --include='package/*.idl'

for patch in patches/webref/*.patch; do
    echo "Applying $patch"
    git apply "$patch"
done

echo "Downloaded to $OUT"
