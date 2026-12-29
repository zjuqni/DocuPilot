#!/usr/bin/env bash
# Optional CachyOS runtime for local development only. No root, no system installation.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p .local-tools/runtime
packages=$(pacman -Sp --print-format '%n %l %h' tesseract tesseract-data-spa tesseract-data-eng espeak-ng antiword whisper-cpp)
while read -r name url digest; do
 case "$name" in leptonica|tesseract|tesseract-data-spa|tesseract-data-eng|libsonic|pcaudiolib|espeak-ng|antiword|ggml|whisper-cpp) ;; *) continue;; esac
 file=".local-tools/$name.pkg"
 if ! echo "$digest  $file" | sha256sum -c - >/dev/null 2>&1; then
   curl --proto '=https' --proto-redir '=https' -fsSL --max-time 60 --retry 2 -o "$file" "$url"
 fi
 echo "$digest  $file" | sha256sum -c -
 bsdtar -xf "$file" -C .local-tools/runtime usr/
done <<< "$packages"
if [[ "${1:-}" == "--with-model" ]]; then
  model=.local-tools/runtime/usr/share/ggml-tiny.bin
  expected=be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21
  if ! echo "$expected  $model" | sha256sum -c - >/dev/null 2>&1; then
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 -o "$model.tmp" https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin
    echo "$expected  $model.tmp" | sha256sum -c -
    mv "$model.tmp" "$model"
  fi
fi
