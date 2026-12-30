#!/bin/sh
# Runs a shirma-cli over the whole set and prints one table.
#   run_all.sh <shirma-cli> <corpus> <out> [document|variant ...]
# Needs SHIRMA_PDFIUM (the recognition files lie next to it), PYTHON with the packages of requirements.txt, soffice.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
exec "${PYTHON:-python3}" "$here/run_all.py" "$@"
