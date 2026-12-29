#!/bin/sh
# Signs a finished update and publishes it on GitHub: release.sh "What is new, in the interface language" "The same in English"
# Everything is checked before anything is sent; the release becomes the latest only when all its files are in place.
set -eu
notes=${1:?say what is new, in the interface language}
english=${2:?the same in English}
stop() { echo "$1" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
repo=ArgenTimo/shirma
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
key=${SHIRMA_RELEASE_KEY:-$HOME/.config/shirma/release.key}
folder="$root/target/installer"
installer="$folder/Shirma-Update-$version.exe"
stamp="$root/target/win/built-from"

changes=$(git -C "$root" status --porcelain)
[ -z "$changes" ] || stop "there are uncommitted changes"
[ "$(git -C "$root" symbolic-ref --short HEAD)" = main ] || stop "releases are made from the branch main"
head=$(git -C "$root" rev-parse HEAD)

# The stamp comes from build-windows.sh; the installer must have been built after it.
[ -s "$installer" ] || stop "no $installer: run build-installer.sh update"
[ -s "$stamp" ] || stop "shirma.exe is not from a clean commit: run build-windows.sh, then build-installer.sh update"
built=$(cat "$stamp")
exe=$(sha256sum < "$root/target/win/x86_64-pc-windows-gnu/release/shirma.exe")
[ "$built" = "$head $exe" ] || stop "shirma.exe was built from another commit: run build-windows.sh, then build-installer.sh update"
[ "$installer" -nt "$stamp" ] || stop "the installer is older than shirma.exe: run build-installer.sh update"

# Drafts are in this list too.
known=$(gh api --paginate "repos/$repo/releases" --jq '.[].tag_name')
newest=$(printf '%s\nv%s\n' "$known" "$version" | sort -V | tail -1)
if printf '%s\n' "$known" | grep -qxF "v$version"; then
  stop "v$version already exists. If it is a draft left by a failure: gh release delete v$version --repo $repo"
fi
[ "$newest" = "v$version" ] || stop "$newest is already out, $version is older"

tool() { (cd "$root" && cargo run -q --locked --release -p shirma-update --bin shirma-release -- "$@"); }
public=$(tool public "$key")
[ "$public" = "$(tr -d '[:space:]' < "$root/crates/shirma-app/release-key.pub")" ] ||
  stop "this is not the key that installed programs trust"
tool sign "$key" "$installer" "$version" "$notes"

git -C "$root" push origin HEAD:main
# A draft first. If anything fails before it is published, it is removed.
trap 'gh release delete "v$version" --repo "$repo" --yes || echo "remove the draft v$version by hand" >&2' EXIT
trap 'exit 1' INT TERM HUP
gh release create "v$version" --repo "$repo" --target "$head" --draft --title "Shirma $version" --notes "$english" \
  "$installer" "$folder/latest.json" "$folder/latest.json.sig"
there=$(gh release view "v$version" --repo "$repo" --json assets --jq '.assets[] | "\(.name) \(.size) \(.digest)"' | sort)
here=$(cd "$folder" && for f in "Shirma-Update-$version.exe" latest.json latest.json.sig; do
  echo "$f $(wc -c < "$f" | tr -d ' ') sha256:$(sha256sum < "$f" | cut -d' ' -f1)"
done | sort)
[ "$there" = "$here" ] || stop "GitHub does not have the same files"
# From here on a failure may come after GitHub has already published: never delete.
trap - EXIT
gh release edit "v$version" --repo "$repo" --draft=false --latest ||
  stop "not known whether v$version was published: look at https://github.com/$repo/releases"
