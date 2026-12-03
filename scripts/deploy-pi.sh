#!/usr/bin/env bash
# Install local dictation for the current user on Linux (including WSLg).
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $(uname -s) != Linux ]]; then
    printf 'This installer supports Linux and WSL only.\n' >&2
    exit 1
fi

data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
root="$data_home/oly-dictation"
settings="${PI_CODING_AGENT_DIR:-$HOME/.pi/agent}/settings.json"
source_model="${OLY_MODELS_DIR:-$PWD/models}/sherpa-onnx-whisper-small"
build_root="${CARGO_TARGET_DIR:-$PWD/target}"
build="$build_root/debug"
bin="$root/target/debug"
extension="$root/.pi/extensions/dictate.ts"
model_files=(small-encoder.int8.onnx small-decoder.int8.onnx small-tokens.txt)

for file in "${model_files[@]}"; do
    if [[ ! -s "$source_model/$file" ]]; then
        printf 'Missing %s. Run bash scripts/setup-speech.sh first.\n' "$source_model/$file" >&2
        exit 1
    fi
done

cargo build --locked --bin oly-stt --target-dir "$build_root"
for file in oly-stt libsherpa-onnx-c-api.so libonnxruntime.so; do
    if [[ ! -s "$build/$file" ]]; then
        printf 'Missing native build output: %s\n' "$build/$file" >&2
        exit 1
    fi
done

install -d "$bin" "$(dirname "$extension")" "$root/config" "$root/models/sherpa-onnx-whisper-small"
install -m 644 src/pi/dictate.ts "$extension"
install -m 644 config/alsa-wsl.conf "$root/config/alsa-wsl.conf"
install -m 755 "$build/oly-stt" "$bin/oly-stt-native"
install -m 644 "$build/libsherpa-onnx-c-api.so" "$build/libonnxruntime.so" "$bin/"
for file in "${model_files[@]}"; do
    install -m 644 "$source_model/$file" "$root/models/sherpa-onnx-whisper-small/$file"
done

launcher=$(mktemp)
trap 'rm -f -- "$launcher"' EXIT
cat > "$launcher" <<'SH'
#!/bin/sh
set -eu
bin_dir=$(dirname -- "$0")
export OLY_MODELS_DIR="${OLY_MODELS_DIR:-$bin_dir/../../models}"
exec "$bin_dir/oly-stt-native" "$@"
SH
install -m 755 "$launcher" "$bin/oly-stt"
# Check that the installed binary and its shared libraries can load without opening the mic.
"$bin/oly-stt" </dev/null

python3 - "$settings" "$extension" "$PWD/.pi/extensions/dictate.ts" \
    "$data_home/norsk-dictation/.pi/extensions/dictate.ts" <<'PY'
import json
import os
import stat
import sys
import tempfile
from pathlib import Path

settings, extension, checkout, previous = (Path(p).resolve() for p in sys.argv[1:])
try:
    config = json.loads(settings.read_text(encoding="utf-8"))
except FileNotFoundError:
    config = {}
except ValueError as error:
    sys.exit(f"Cannot update {settings}: {error}")
if not isinstance(config, dict):
    sys.exit(f"Cannot update {settings}: expected a JSON object")
paths = config.get("extensions", [])
if not isinstance(paths, list) or not all(isinstance(p, str) for p in paths):
    sys.exit(f"Cannot update {settings}: expected an array of extension paths")
# Remove registrations for the old project-local path or previous install name.
updated = [p for p in paths if p not in (str(checkout), str(previous))]
if str(extension) not in updated:
    updated.append(str(extension))
if updated != paths:
    config["extensions"] = updated
    settings.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=settings.parent, mode="w", encoding="utf-8", delete=False) as file:
        temporary = Path(file.name)
        try:
            if settings.exists():
                temporary.chmod(stat.S_IMODE(settings.stat().st_mode))
            json.dump(config, file, indent=2, ensure_ascii=False)
            file.write("\n")
            file.close()
            os.replace(temporary, settings)
        finally:
            temporary.unlink(missing_ok=True)
PY

printf 'Installed in %s\nRegistered in %s\nRestart Pi and press Ctrl+Alt+Space to toggle dictation.\n' "$root" "$settings"
