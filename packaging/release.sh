#!/bin/sh
# Подписывает готовое обновление и выкладывает его на GitHub: release.sh "Что нового"
set -eu
notes=${1:?напишите, что нового}
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
key=${SHIRMA_RELEASE_KEY:-$HOME/.config/shirma/release.key}
folder="$root/target/installer"
[ -z "$(git -C "$root" status --porcelain)" ] || { echo "есть незакоммиченные правки"; exit 1; }
(cd "$root" && cargo run -q --release -p shirma-update --bin shirma-release -- \
  sign "$key" "$folder/Shirma-Update-$version.exe" "$version" "$notes")
git -C "$root" push origin HEAD:main
# Сначала черновик: выпуск становится виден, когда все файлы уже на месте.
gh release create "v$version" --repo ArgenTimo/shirma --target "$(git -C "$root" rev-parse HEAD)" --draft --title "Ширма $version" --notes "$notes" \
  "$folder/Shirma-Update-$version.exe" "$folder/latest.json" "$folder/latest.json.sig"
gh release edit "v$version" --repo ArgenTimo/shirma --draft=false --latest
