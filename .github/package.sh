#!/bin/bash
# Packs the finished program with all licences: package.sh <version tag>
set -euo pipefail
cd "$(dirname "$0")/.."

# jq for Windows ends its lines with a carriage return.
version=$(cargo metadata --no-deps --format-version 1 |
    jq -r '.packages[] | select(.name == "fhrg-ui") | .version' | tr -d '\r')
if [ "$1" != "v$version" ]; then
    echo "The tag $1 does not match the version $version" >&2
    exit 1
fi

name="forza-gearbox-$1-windows-x64"
rm -rf "$name" "$name.zip"
mkdir "$name"
cp target/release/forza-gearbox.exe LICENSE "$name"
.github/third-party-licenses.sh > "$name/THIRD-PARTY-LICENSES.txt"
grep -q '^gpui 0' "$name/THIRD-PARTY-LICENSES.txt"
grep -q 'SIL OPEN FONT LICENSE' "$name/THIRD-PARTY-LICENSES.txt"
7z a -bso0 "$name.zip" "$name"
sha256sum "$name.zip" > "$name.zip.sha256"
