#!/bin/sh
# Checks release.sh and the stamp of build-windows.sh on a copy of the repository, with a stand-in for GitHub and Docker.
# Nothing is sent anywhere: the remote is a folder, the key is made here.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}" FAKE="$t/github" REAL_CARGO
REAL_CARGO=$(command -v cargo)
mkdir -p "$t/bin" "$FAKE"
git clone -q --bare "$root" "$t/origin.git"
git clone -q "$root" "$t/repo"
cd "$t/repo"
git checkout -q -B main; git remote set-url origin "$t/origin.git"; git push -qf origin main
git config user.name test; git config user.email test@example.invalid
cp "$root/packaging/release.sh" "$root/packaging/build-windows.sh" packaging/
cp "$root/crates/shirma-update/src/bin/shirma-release.rs" crates/shirma-update/src/bin/

cat > "$t/bin/docker" <<'X'
#!/bin/sh
d=target/win/x86_64-pc-windows-gnu/release; mkdir -p $d; date +%N > $d/shirma.exe
[ -z "${EDIT_DURING_BUILD:-}" ] || echo >> README.md
X
cat > "$t/bin/cargo" <<'X'
#!/bin/sh
[ "$1" = vendor ] || exec "$REAL_CARGO" "$@"
X
# $FAKE/tags: published; $FAKE/draft: files of the draft; GH_FAIL: the step that fails.
cat > "$t/bin/gh" <<'X'
#!/bin/sh
step="$1 $2"; [ "$1" = api ] && step=api
[ "${GH_FAIL:-}" != "$step" ] || { [ "$step" != "release create" ] || mkdir -p "$FAKE/draft"; exit 1; }
case $step in
  api) cat "$FAKE/tags"; [ ! -d "$FAKE/draft" ] || echo "$OLD_DRAFT" ;;
  "release create") mkdir "$FAKE/draft"; for f; do [ ! -f "$f" ] || cp "$f" "$FAKE/draft/"; done
    [ -z "${GH_CUT:-}" ] || : > "$FAKE/draft/latest.json" ;;
  "release view") cd "$FAKE/draft"; for f in *; do echo "$f $(wc -c < "$f") sha256:$(sha256sum < "$f" | cut -d' ' -f1)"; done ;;
  "release edit") mv "$FAKE/draft" "$FAKE/latest" ;;
  "release delete") rm -r "$FAKE/draft" ;;
esac
X
chmod +x "$t"/bin/*; PATH="$t/bin:$PATH"; export PATH
tool() { cargo run -q --locked --release -p shirma-update --bin shirma-release -- "$@"; }
export SHIRMA_RELEASE_KEY="$t/key"
tool key "$t/key" > crates/shirma-app/release-key.pub
git add -A; git commit -qm "test key"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); export OLD_DRAFT="v$version"
installer="target/installer/Shirma-Update-$version.exe"
build() { sh packaging/build-windows.sh >/dev/null; mkdir -p target/installer; sleep 0.05; date +%N > "$installer"; }
reset() { rm -rf "${FAKE:?}"/*; echo v0.0.1 > "$FAKE/tags"; }
refuse() { # what it is about, the words expected; the environment comes from the caller
  if out=$(sh packaging/release.sh "Новое" "New" 2>&1); then echo "FAILED, published: $1"; exit 1; fi
  case $out in *"$2"*) ;; *) echo "FAILED, wrong reason: $1: $out"; exit 1 ;; esac
  [ ! -e "$FAKE/latest" ] || { echo "FAILED, latest changed: $1"; exit 1; }
  echo "ok: $1"
}
reset; refuse "no installer" "run build-installer.sh"
mkdir -p target/installer; echo x > "$installer"; refuse "no stamp" "not from a clean commit"
build; echo >> README.md; refuse "uncommitted changes" "uncommitted"
build; git checkout -q README.md; refuse "built with uncommitted changes" "not from a clean commit"
EDIT_DURING_BUILD=1 build; git checkout -q README.md; refuse "changed during the build" "not from a clean commit"
SHIRMA_KEY=abc build; refuse "built with a test key" "not from a clean commit"
build; git commit -q --allow-empty -m next; refuse "built from another commit" "another commit"
build; sh packaging/build-windows.sh >/dev/null; refuse "an old installer" "older than shirma.exe"
build; echo x >> target/win/x86_64-pc-windows-gnu/release/shirma.exe; refuse "another shirma.exe" "another commit"
build; git checkout -q -b other; refuse "another branch" "branch main"; git checkout -q main
echo "v$version" >> "$FAKE/tags"; refuse "an existing version" "already exists"; reset
echo v99.0.0 >> "$FAKE/tags"; refuse "an older version" "is older"; reset
mkdir "$FAKE/draft"; refuse "a forgotten draft" "already exists"; reset
tool key "$t/other" >/dev/null; SHIRMA_RELEASE_KEY="$t/other"; refuse "another key" "not the key"; SHIRMA_RELEASE_KEY="$t/key"
for step in api "release create" "release view" "release edit"; do
  export GH_FAIL="$step"; refuse "GitHub fails at: $step" ""
  [ "$step" = "release edit" ] || [ ! -e "$FAKE/draft" ] || { echo "FAILED, draft left: $step"; exit 1; }
  reset
done
unset GH_FAIL
export GH_CUT=1; refuse "a damaged upload" "same files"; unset GH_CUT
[ ! -e "$FAKE/draft" ] || { echo "FAILED, draft left"; exit 1; }
git remote set-url origin "$t/nowhere"; refuse "no push" ""; [ ! -e "$FAKE/draft" ]; git remote set-url origin "$t/origin.git"
sh packaging/release.sh "Новое" "New" >/dev/null 2>&1
[ "$(ls "$FAKE/latest" | wc -l)" = 3 ] && [ "$(git -C "$t/origin.git" rev-parse main)" = "$(git rev-parse HEAD)" ]
echo "ok: a good release is published"
