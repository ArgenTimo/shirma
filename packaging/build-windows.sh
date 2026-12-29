#!/bin/sh
# Собирает shirma.exe в контейнере. Rust и скачанные библиотеки берутся с этой машины только для чтения.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
# Своя копия исходников библиотек: контейнер не может изменить общий склад Cargo этой машины.
mkdir -p "$root/target/win" "$root/crates/shirma-app/gen"
(cd "$root" && cargo vendor --locked --quiet target/vendor >/dev/null)
docker run --rm --network none --user "$(id -u):$(id -g)" \
  -v "$root:/src:ro" -v "$root/target/win:/src/target/win" -v "$root/crates/shirma-app/gen:/src/crates/shirma-app/gen" -v "$HOME/.rustup:/rustup:ro" -v "$HOME/.cargo/bin:/tools:ro" \
  -e CARGO_HOME=/tmp/cargo -e RUSTUP_HOME=/rustup -e RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.101.0}" -e HOME=/tmp \
  -e CARGO_TARGET_DIR=/src/target/win -e CARGO_NET_OFFLINE=true \
  ${SHIRMA_RELEASES:+-e SHIRMA_RELEASES="$SHIRMA_RELEASES"} ${SHIRMA_KEY:+-e SHIRMA_KEY="$SHIRMA_KEY"} \
  -e CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc-posix \
  -w /src shirma-win-build \
  sh -c 'PATH=/tools:$PATH cargo build --locked -j4 --config "source.crates-io.replace-with=\"vendor\"" --config "source.vendor.directory=\"/src/target/vendor\"" --release --target x86_64-pc-windows-gnu -p shirma-app --features tauri/custom-protocol'
