#!/usr/bin/env bash
# Install dictation for a Pi project or for the current user on Linux (including WSLg).
set -euo pipefail

usage() {
    printf '%s\n' 'Usage: deploy-pi.sh [--global | --local [PROJECT_DIR]]' \
        '  --global  Install for the current user across projects.' \
        '  --local   Install for PROJECT_DIR, or the current directory if omitted.' \
        'With no arguments, prompt for the install scope (default: local).'
}

if [[ $# -eq 0 ]]; then
    if [[ ! -t 0 ]]; then
        printf 'Specify --local or --global when running without a terminal.\n' >&2
        exit 2
    fi
    while true; do
        if ! read -r -p 'Install project-locally or globally? [L/g] ' scope; then
            printf '\nInstallation cancelled.\n' >&2
            exit 1
        fi
        case "${scope,,}" in
            ''|l|local) set -- --local; break ;;
            g|global) set -- --global; break ;;
            *) printf 'Enter local or global.\n' >&2 ;;
        esac
    done
fi

case "$1" in
    --global) [[ $# -eq 1 ]] || { usage >&2; exit 2; } ;;
    --local) [[ $# -le 2 && ${2-} != -* ]] || { usage >&2; exit 2; } ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac

project=$(CDPATH= cd -- "${2-.}" && pwd -P)
CDPATH= cd -- "$(dirname -- "$0")/.."

if [[ $(uname -s) != Linux ]]; then
    printf 'This installer supports Linux and WSL only.\n' >&2
    exit 1
fi

extension_path='.pi/extensions/dictate.ts'
data_home="$(realpath -m -- "${XDG_DATA_HOME:-$HOME/.local/share}")"
global_root="$data_home/oly-dictation"
global_settings="${PI_CODING_AGENT_DIR:-$HOME/.pi/agent}/settings.json"
global_legacy=(--legacy "$PWD/$extension_path" --legacy "$data_home/norsk-dictation/$extension_path")
local_root="$project/.pi/oly-dictation"
local_settings="$project/.pi/settings.json"
legacy=()
if [[ $1 == --local ]]; then
    root="$local_root"
    settings="$local_settings"
    registration="oly-dictation/$extension_path"
    other_scope=global
    other_settings="$global_settings"
    other=(--bundle "$global_root" --bundle "$data_home/norsk-dictation" --legacy "$PWD/$extension_path")
else
    root="$global_root"
    settings="$global_settings"
    registration="$root/$extension_path"
    legacy=("${global_legacy[@]}")
    other_scope=project-local
    other_settings="$local_settings"
    other=(--bundle "$local_root")
fi

pi_settings() { python3 scripts/pi-settings.py "$@"; }
# Validate both files before doing any work. Same-scope registrations are updates.
pi_settings check "$settings"
conflict=$(pi_settings check "$other_settings" "${other[@]}")
if [[ -n $conflict ]]; then
    printf 'A %s dictation install is registered in %s.\n' "$other_scope" "$other_settings" >&2
    if [[ ! -t 0 ]]; then
        printf 'Installation cancelled. Rerun in a terminal to confirm the uninstall.\n' >&2
        exit 1
    fi
    if [[ $other_scope == global ]]; then
        printf 'Uninstalling it will remove dictation from other projects that use the global copy.\n' >&2
    fi
    if ! read -r -p 'Uninstall the existing copy and continue, or cancel? [u/C] ' answer ||
        [[ ${answer,,} != u && ${answer,,} != uninstall ]]; then
        printf '\nInstallation cancelled. No changes made.\n' >&2
        exit 1
    fi
fi
source_model="${OLY_MODELS_DIR:-$PWD/models}/sherpa-onnx-whisper-small"
build_root="${CARGO_TARGET_DIR:-$PWD/target}"
build="$build_root/debug"
bin="$root/target/debug"
extension="$root/$extension_path"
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

pi_settings register "$settings" --extension "$registration" "${legacy[@]}"
if [[ -n $conflict ]]; then
    pi_settings uninstall "$other_settings" --keep-bundle "$root" "${other[@]}"
fi

printf 'Installed in %s\nRegistered in %s\nRestart Pi and press Ctrl+Alt+Space to toggle dictation.\n' "$root" "$settings"
