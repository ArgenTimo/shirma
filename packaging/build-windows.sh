#!/bin/sh
# Builds shirma.exe in a container. Rust and downloaded crates come from this machine read-only.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
# Our own copy of crate sources: the container cannot change the shared Cargo registry of this machine.
mkdir -p "$root/target/win" "$root/crates/shirma-app/gen"
# release.sh accepts shirma.exe only with this stamp: the commit and the checksum.
stamp="$root/target/win/built-from"
rm -f "$stamp"
source_state() { git -C "$root" rev-parse HEAD && git -C "$root" status --porcelain; }
before=$(source_state)
(cd "$root" && cargo vendor --locked --quiet target/vendor >/dev/null)
docker run --rm --network none --user "$(id -u):$(id -g)" \
  -v "$root:/src:ro" -v "$root/target/win:/src/target/win" -v "$root/crates/shirma-app/gen:/src/crates/shirma-app/gen" -v "$HOME/.rustup:/rustup:ro" -v "$HOME/.cargo/bin:/tools:ro" \
  -e CARGO_HOME=/tmp/cargo -e RUSTUP_HOME=/rustup -e RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.101.0}" -e HOME=/tmp \
  -e CARGO_TARGET_DIR=/src/target/win -e CARGO_NET_OFFLINE=true \
  ${SHIRMA_RELEASES:+-e SHIRMA_RELEASES="$SHIRMA_RELEASES"} ${SHIRMA_KEY:+-e SHIRMA_KEY="$SHIRMA_KEY"} \
  -e CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc-posix \
  -w /src shirma-win-build \
  sh -c 'PATH=/tools:$PATH cargo build --locked -j4 --config "source.crates-io.replace-with=\"vendor\"" --config "source.vendor.directory=\"/src/target/vendor\"" --release --target x86_64-pc-windows-gnu -p shirma-app --features tauri/custom-protocol'
# No stamp for uncommitted changes, a commit made during the build, or a build with a test address or key.
if [ "$before" = "$(git -C "$root" rev-parse HEAD)" ] && [ "$before" = "$(source_state)" ] && [ -z "${SHIRMA_RELEASES:-}${SHIRMA_KEY:-}" ]; then
  echo "$before $(sha256sum < "$root/target/win/x86_64-pc-windows-gnu/release/shirma.exe")" > "$stamp"
else
  echo "built, but not for a release: uncommitted changes or test settings"
fi
