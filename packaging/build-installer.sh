#!/bin/sh
# Builds the installer from shirma.exe (run packaging/build-windows.sh first).
#   build-installer.sh full    with the model, for the first installation
#   build-installer.sh update  without the model, for the update button
# Needs: WINEPREFIX with Inno Setup 6, LLAMA (unpacked llama.cpp for Windows), VCRT (Microsoft libraries).
set -eu
kind=${1:?full or update}
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
stage="$root/target/stage"
rm -rf "$stage"; mkdir -p "$stage/llama" "$stage/licenses"
bin="$root/target/win/x86_64-pc-windows-gnu/release"
cp "$bin/shirma.exe" "$bin/WebView2Loader.dll" "$root/crates/shirma-app/icons/icon.ico" "$stage/"
# From llama.cpp only the server and the compute backends.
for f in llama-server.exe llama-server-impl.dll llama-common.dll llama.dll mtmd.dll ggml.dll ggml-base.dll ggml-vulkan.dll libomp.dll; do
  cp "$LLAMA/$f" "$stage/llama/"
done
cp "$LLAMA"/ggml-cpu-*.dll "$stage/llama/"
cp "$root/models/pdfium-win/bin/pdfium.dll" "$stage/llama/"
# Reading scans: ONNX Runtime and PP-OCR models.
unzip -qjo "$root/models/dl/onnxruntime-win-x64-1.32.0.zip" '*/lib/onnxruntime.dll' -d "$stage/llama/"
unzip -qjo "$root/models/dl/onnxruntime-win-x64-1.32.0.zip" '*/LICENSE' '*/ThirdPartyNotices.txt' -d "$stage/licenses/onnxruntime"
for f in lines.onnx layout.onnx letters-small.onnx letters-medium.onnx letters.onnx letters.txt latin.onnx latin.txt; do cp "$root/models/ocr/$f" "$stage/llama/"; done
cp "$root/models/pdfium-win/LICENSE" "$stage/licenses/PDFium.txt"
cp "$LLAMA/LICENSE-LLVM-OpenMP" "$stage/licenses/"
for f in msvcp140 msvcp140_1 vcruntime140 vcruntime140_1; do cp "$VCRT/$f.dll_amd64" "$stage/llama/$f.dll"; done
cp "$root"/packaging/licenses/* "$stage/licenses/"
iscc=$(find "$WINEPREFIX" -iname ISCC.exe | head -1)
mkdir -p "$root/target/installer"
w() { winepath -w "$1"; }
set -- "/DVersion=$version" "/DStage=$(w "$stage")" "/O$(w "$root/target/installer")"
if [ "$kind" = full ]; then
  set -- "$@" "/DModel=$(w "$root/models/Qwen3.5-4B-Q4_K_M.gguf")" "/DOutputName=Shirma-Setup-$version"
else
  set -- "$@" "/DOutputName=Shirma-Update-$version"
fi
wine "$iscc" /Qp "$@" "$(w "$root/packaging/shirma.iss")"
ls -l "$root/target/installer"
