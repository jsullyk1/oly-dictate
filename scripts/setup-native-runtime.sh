#!/usr/bin/env bash
# Explicit, checksum-pinned native runtime archives; Python stdlib parses JSON only.
set -euo pipefail
cd "$(dirname "$0")/.."
case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    MINGW*|MSYS*|CYGWIN*) os=windows ;;
    *) printf 'Unsupported setup host; see assets/runtime/sherpa-1.13.8.json\n' >&2; exit 1 ;;
esac
case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    *) printf 'Unsupported setup architecture\n' >&2; exit 1 ;;
esac
root="${SHERPA_ONNX_ARCHIVE_DIR:-$PWD/native/archives}"
mkdir -p "$root"
IFS=$'\t' read -r name hash url < <(python3 - "${1:-$os-$arch}" <<'PY'
import json, sys
j = json.load(open('assets/runtime/sherpa-1.13.8.json'))
a = j['archives'][sys.argv[1]]
print(a['name'], a['sha256'], j['release'] + '/' + a['name'], sep='\t')
PY
)
check() {
    python3 - "$1" "$hash" <<'PY'
import hashlib, sys
h = hashlib.sha256()
with open(sys.argv[1], 'rb') as f:
    for chunk in iter(lambda: f.read(1024 * 1024), b''):
        h.update(chunk)
sys.exit(0 if h.hexdigest() == sys.argv[2] else 1)
PY
}
if [[ ! -f "$root/$name" ]] || ! check "$root/$name"; then
    curl --fail --location --retry 3 "$url" --output "$root/$name.part"
    check "$root/$name.part" || { printf 'Runtime checksum mismatch\n' >&2; exit 1; }
    mv "$root/$name.part" "$root/$name"
fi
printf 'Verified sherpa-onnx 1.13.8 archive: %s\n' "$root/$name"
