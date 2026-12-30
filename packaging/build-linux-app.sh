#!/bin/sh
# Puts the Linux program together in target/linux-app after packaging/build-linux.sh.
# LLAMA is the llama.cpp folder for Linux. New files replace old ones, a running program keeps working.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
parts="$root/target/linux-app/lib/shirma/llama"
notices="$root/target/linux-app/lib/shirma/licenses"
mkdir -p "$root/target/linux-app/bin" "$parts" "$notices"
cp --remove-destination "$root"/packaging/licenses/* "$notices/"
tar xzf "$root/models/dl/onnxruntime-linux-x64-1.32.0.tgz" -C "$parts" --strip-components=2 --wildcards '*/lib/libonnxruntime.so.1.32.0'
mv -f "$parts/libonnxruntime.so.1.32.0" "$parts/libonnxruntime.so"
cp -a --remove-destination "$LLAMA"/lib*.so* "$LLAMA/llama-server" "$parts/"
cp --remove-destination "$root"/models/ocr/* "$root/models/pdfium-linux/lib/libpdfium.so" "$parts/"
cp --remove-destination "$root/target/linux/release/shirma" "$root/target/linux-app/bin/"
ln -sfn shirma "$root/target/linux-app/lib/Shirma"
