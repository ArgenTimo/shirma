#!/bin/sh
# Signs a finished update and publishes it on GitHub: release.sh "What is new, in the interface language" "The same in English"
set -eu
notes=${1:?say what is new, in the interface language}
english=${2:?the same in English}
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
key=${SHIRMA_RELEASE_KEY:-$HOME/.config/shirma/release.key}
folder="$root/target/installer"
[ -z "$(git -C "$root" status --porcelain)" ] || { echo "there are uncommitted changes"; exit 1; }
(cd "$root" && cargo run -q --release -p shirma-update --bin shirma-release -- \
  sign "$key" "$folder/Shirma-Update-$version.exe" "$version" "$notes")
git -C "$root" push origin HEAD:main
# A draft first: the release becomes visible once all files are in place.
gh release create "v$version" --repo ArgenTimo/shirma --target "$(git -C "$root" rev-parse HEAD)" --draft --title "Shirma $version" --notes "$english" \
  "$folder/Shirma-Update-$version.exe" "$folder/latest.json" "$folder/latest.json.sig"
gh release edit "v$version" --repo ArgenTimo/shirma --draft=false --latest
