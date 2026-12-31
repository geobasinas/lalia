#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MODELS_DIR="$ROOT_DIR/models"
mkdir -p "$MODELS_DIR"

BASE_URL="https://raw.githubusercontent.com/dkaraush/tinyasr/main/models"
for f in en-ru-uk.tzf.gz el.tzf.gz silero_vad.onnx.gz tinylid.bin.gz; do
  if [ ! -f "$MODELS_DIR/$f" ]; then
    echo "Downloading $f..."
    curl -sSL "$BASE_URL/$f" -o "$MODELS_DIR/$f"
  fi
done

echo "Decompressing models..."
gunzip -k -f "$MODELS_DIR"/*.gz

echo "Pruning ru/uk out of en-ru-uk.tzf -> en.tzf..."
python3 "$ROOT_DIR/tools/tzf_tool.py" prune-en "$MODELS_DIR/en-ru-uk.tzf" "$MODELS_DIR/en.tzf"

echo "Packing single-file bilingual bundle -> en-el.tzfb..."
python3 "$ROOT_DIR/tools/tzf_tool.py" bundle \
  "$MODELS_DIR/en.tzf" \
  "$MODELS_DIR/el.tzf" \
  "$MODELS_DIR/silero_vad.onnx" \
  "$MODELS_DIR/tinylid.bin" \
  "$MODELS_DIR/en-el.tzfb"

ls -lh "$MODELS_DIR/en-el.tzfb"
