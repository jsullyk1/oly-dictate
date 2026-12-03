#!/usr/bin/env bash
# Explicit downloads only. Native Rust inference needs no Python environment.
set -euo pipefail
cd "$(dirname "$0")/.."
bash scripts/setup-native-runtime.sh
root="${OLY_MODELS_DIR:-$PWD/models}"
mkdir -p "$root"

fetch() {
    local url="$1" dest="$2" hash="$3"
    if [[ -f "$dest" ]] && printf '%s  %s\n' "$hash" "$dest" | sha256sum --check --status; then
        return
    fi
    curl --fail --location --retry 3 "$url" --output "$dest.part"
    printf '%s  %s\n' "$hash" "$dest.part" | sha256sum --check
    mv "$dest.part" "$dest"
}

model='sherpa-onnx-whisper-small'
archive="$model.tar.bz2"
fetch "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/$archive" \
    "$root/$archive" 486a46afbb7ba798507190ffe02fea2dd726049af212e774537efac6afb210a6
tar --extract --bzip2 --file "$root/$archive" --directory "$root" --no-same-owner --no-same-permissions -- \
    "$model/small-encoder.int8.onnx" "$model/small-decoder.int8.onnx" "$model/small-tokens.txt"

printf '\nWhisper model ready in %s. No Python inference environment is required.\n' "$root"
