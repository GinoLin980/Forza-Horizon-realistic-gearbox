#!/bin/bash
# Prints the licences of everything that ends up in the Windows program.
set -euo pipefail
cd "$(dirname "$0")/.."

line="$(printf '=%.0s' {1..78})"
echo "Realistic Gearbox is free software under the GPL 3.0, see LICENSE."
echo "It contains the following work of others."
printf '\n%s\nBarlow (typeface)\n%s\n\n' "$line" "$line"
cat crates/fhrg-ui/assets/fonts/OFL.txt

target=x86_64-pc-windows-msvc
used=$(cargo tree --locked -p fhrg-ui --target $target -e normal --prefix none -f '{p}' |
    tr -d '\r' | awk '{ sub("^v", "", $2); print $1 " " $2 }' | sort -u)
cargo metadata --locked --format-version 1 --filter-platform $target |
    jq -r '.packages[] | select(.source) | [.name, .version, .license // "see below", .manifest_path] | @tsv' |
    tr -d '\r' | sort -u | while IFS=$'\t' read -r name version license manifest; do
        grep -qxF "$name $version" <<< "$used" || continue
        # jq escapes the backslashes of Windows paths.
        folder=$(dirname "${manifest//\\\\//}")
        printf '\n%s\n%s %s, %s\n%s\n' "$line" "$name" "$version" "$license" "$line"
        find "$folder" -maxdepth 1 -type f \
            \( -iname 'licen[cs]e*' -o -iname 'copying*' -o -iname 'notice*' -o -iname 'unlicense*' \) \
            -exec sh -c 'for f; do printf "\n"; cat "$f"; done' sh {} +
    done
