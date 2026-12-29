#!/bin/sh
# Собирает окно под Linux в контейнере shirma-linux-build. Нужен готовый target/vendor.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$root/target/linux" "$root/crates/shirma-app/gen"
(cd "$root" && cargo vendor --locked --quiet target/vendor >/dev/null)
docker run --rm --network none --user "$(id -u):$(id -g)" \
  -v "$root:/src:ro" -v "$root/target/linux:/src/target/linux" -v "$root/crates/shirma-app/gen:/src/crates/shirma-app/gen" -v "$HOME/.rustup:/rustup:ro" -v "$HOME/.cargo/bin:/tools:ro" \
  -e CARGO_HOME=/tmp/cargo -e RUSTUP_HOME=/rustup -e RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.101.0}" -e HOME=/tmp \
  -e CARGO_TARGET_DIR=/src/target/linux -e CARGO_NET_OFFLINE=true -w /src shirma-linux-build \
  sh -c 'PATH=/tools:$PATH cargo build --locked -j6 --config "source.crates-io.replace-with=\"vendor\"" --config "source.vendor.directory=\"/src/target/vendor\"" --release -p shirma-app --features tauri/custom-protocol'
