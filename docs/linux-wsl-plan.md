# Linux and WSLg verification checklist

See the [design](linux-wsl-design.md). Run the WSLg pass first, then repeat after booting native Linux with the same microphone. Use the same source snapshot on both systems (including any local changes under test), but build and install separately. Record the source revision and any local changes alongside the results.

## 1. Prepare each environment

- Record the OS/distro, `uname -sr`, `uname -m`, Pi version, terminal, and audio server. On WSLg, verify `/mnt/wslg/PulseServer` is a socket and Windows allows microphone access. On native Linux, confirm the intended microphone is selected in sound settings and responds to speech.
- Install the [README prerequisites](../README.md#run-it) for the local distro. WSLg additionally needs the ALSA PulseAudio plugin (`libasound2-plugins` on Ubuntu). Start with normal OS audio settings and no dictation-specific overrides. Do not copy build output or installed helper binaries from the other OS.

## 2. Check dependencies, inference, and installation (criteria 1–2)

From the repository root, on each OS:

```sh
bash scripts/setup-speech.sh
cargo test --locked
node --test tests/pi-dictate.test.mjs
python3 tests/test_deploy.py
cargo test --locked native_detects -- --ignored --test-threads=1
```

Both fixture tests should pass. They exercise the real local model, not the microphone. For a real install without touching the normal Pi settings, use a scratch directory:

```sh
scratch=$(mktemp -d)
export XDG_DATA_HOME="$scratch/data"
export PI_CODING_AGENT_DIR="$scratch/pi"
mkdir -p "$PI_CODING_AGENT_DIR" "$scratch/work"
printf '{"defaultProvider":"openai"}\n' > "$PI_CODING_AGENT_DIR/settings.json"
bash scripts/deploy-pi.sh
python3 -c 'import json, os; from pathlib import Path; s = json.loads((Path(os.environ["PI_CODING_AGENT_DIR"]) / "settings.json").read_text()); assert s["defaultProvider"] == "openai"; assert Path(os.environ["XDG_DATA_HOME"]) / "oly-dictation/.pi/extensions/dictate.ts" in map(Path, s["extensions"])'
cd "$scratch/work"
pi
```

Use a scratch shell so the environment changes do not affect later Pi sessions. If the scratch Pi setup needs provider configuration to open a TUI, use your existing authorized setup for the manual pass; dictation does not need to send a prompt. The installer smoke test does not open a microphone.

## 3. Check real dictation in Pi (criteria 1, 3)

- **Given** a fresh Pi session outside the checkout with an empty editor, **when** you run `/dictate`, wait for **Recording**, speak a short English phrase, and press Enter while the recording panel is open, **then** the English transcript appears once as an unsent draft.
- **Given** the English draft is still in the editor, **when** you start via **Ctrl+Alt+Space** or **Ctrl+Alt+D**, speak a Norwegian phrase after **Recording**, and stop with the same shortcut or Enter, **then** the Norwegian transcript appends once without sending. If neither shortcut reaches Pi, save the draft elsewhere and retry via `/dictate` to distinguish terminal input from audio routing.
- **Given** the draft contains text, **when** you cancel a new recording with Esc and repeat during decoding if time permits, **then** the draft stays unchanged, including after any late result. Verify that a new turn still starts.

## 4. Close any verification gaps (criteria 2, 4)

- In `tests/pi-dictate.test.mjs`, cover the helper spawn environment without real audio. **Given** no WSLg socket, **when** Pi spawns the helper, **then** it passes through the existing audio environment. **Given** a WSLg socket, **when** Pi spawns the helper, **then** it supplies missing PulseAudio/ALSA defaults only in the child and preserves caller overrides. Exercise both cases independently of the host. If a behavior change is needed, first confirm the regression test fails as expected, make the smallest fix, then rerun the suites.
- If live audio fails, record the exact error and first verify the OS default source (or Windows permissions and the WSLg source). Fix a reproduced code issue with a failing test first; don't introduce a new audio backend without evidence.
- Update `README.md` only with confirmed prerequisites or workarounds. Keep hardware and software results separate:

| Platform | Build, suites, real install | EN/NO fixture decode | Live EN/NO and Esc | Shortcut |
| --- | --- | --- | --- | --- |
| Ubuntu WSL2 / WSLg | Suites and scratch install passed; fresh Pi TUI still pending | Both passed | Pending | Pending |
| Native Linux | Pending | Pending | Pending | Pending |
