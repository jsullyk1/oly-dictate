# Linux and WSLg verification checklist

See the [design](linux-wsl-design.md). Run the WSLg pass first, then repeat after booting native Linux with the same microphone. Use the same source snapshot on both systems (including any local changes under test), but build and install separately. Record the source revision and any local changes alongside the results.

## 1. Prepare each environment

- Record the OS/distro, `uname -sr`, `uname -m`, Pi version, terminal, and audio server. On WSLg, verify `/mnt/wslg/PulseServer` is a socket and Windows allows microphone access. On native Linux, confirm the intended microphone is selected in sound settings and responds to speech.
- Install the [README prerequisites](../README.md#run-it) for the local distro and use Node.js 24 for the extension tests. WSLg additionally needs the ALSA PulseAudio plugin (`libasound2-plugins` on Ubuntu). Start with normal OS audio settings and no dictation-specific overrides. Do not copy build output or installed helper binaries from the other OS.

## 2. Check dependencies, inference, and installation (criteria 1–2)

From the repository root, on each OS:

```sh
bash scripts/setup-speech.sh
cargo test --locked
node --experimental-test-module-mocks --test tests/pi-dictate.test.mjs
python3 -m unittest discover -s tests -p test_deploy.py
OLY_ENGLISH_TEST_WAV=/path/to/english.wav \
OLY_NORWEGIAN_TEST_WAV=/path/to/norwegian.wav \
  cargo test --locked native_detects -- --ignored --test-threads=1
```

Supply short mono WAVs with clear English and Norwegian speech. The fixture tests check the detected language and that the transcript is nonempty. They exercise the real local model, not the microphone. For a real install without touching the normal Pi settings, use a scratch directory:

```sh
scratch=$(mktemp -d)
export XDG_DATA_HOME="$scratch/data"
export PI_CODING_AGENT_DIR="$scratch/pi"
mkdir -p "$PI_CODING_AGENT_DIR" "$scratch/work"
printf '{"defaultProvider":"openai"}\n' > "$PI_CODING_AGENT_DIR/settings.json"
bash scripts/deploy-pi.sh --global
bash scripts/deploy-pi.sh --global  # verify reinstall does not duplicate the registration
python3 -c 'import json, os; from pathlib import Path; s = json.loads((Path(os.environ["PI_CODING_AGENT_DIR"]) / "settings.json").read_text()); assert s["defaultProvider"] == "openai"; assert list(map(Path, s["extensions"])) == [Path(os.environ["XDG_DATA_HOME"]) / "oly-dictation/.pi/extensions/dictate.ts"]'
cd "$scratch/work"
pi
```

Use a scratch shell so the environment changes do not affect later Pi sessions. If the scratch Pi setup needs provider configuration to open a TUI, use your existing authorized setup for the manual pass; dictation does not need to send a prompt. The installer smoke test does not open a microphone.

## 3. Check real dictation in Pi (criteria 1, 3)

- **Given** a fresh Pi session outside the checkout with an empty editor, **when** you run `/dictate`, wait for **Recording**, speak a short English phrase, and press Enter while the recording panel is open, **then** the English transcript appears once as an unsent draft.
- **Given** the English draft is still in the editor, **when** you start via **Ctrl+Alt+Space** or **Ctrl+Alt+D**, speak a Norwegian phrase after **Recording**, and stop with the same shortcut or Enter, **then** the Norwegian transcript appends once without sending. If neither shortcut reaches Pi, save the draft elsewhere and retry via `/dictate` to distinguish terminal input from audio routing.
- **Given** the draft contains text, **when** you cancel a new recording with Esc and repeat during decoding if time permits, **then** the draft stays unchanged, including after any late result. Verify that a new turn still starts.

## 4. Close any verification gaps (criteria 2, 4)

- `tests/pi-dictate.test.mjs` checks the helper spawn environment without real audio: native Linux passes through the caller's settings, a non-socket at the WSLg path does not trigger the WSLg defaults, and a WSLg socket fills missing defaults only in the child. The tests simulate the socket independently of the host.
- If live audio fails, record the exact error and first verify the OS default source (or Windows permissions and the WSLg source). Fix a reproduced code issue with a failing test first; don't introduce a new audio backend without evidence.
- Update `README.md` only with confirmed prerequisites or workarounds. Keep hardware and software results separate:

| Platform | Build, suites, real install | EN/NO fixture decode | Live EN/NO and Esc | Shortcut |
| --- | --- | --- | --- | --- |
| Ubuntu WSL2 / WSLg | Earlier suites and scratch install passed; rerun on the current source | Both passed on the earlier source | Pending | Pending |
| Native Ubuntu 26.04.1 LTS | Rust and Pi suites passed; scratch install and reinstall passed; fresh Pi TUI loaded the registered extension outside the checkout | Both passed | Pending (draft append and Esc passed with a simulated helper) | Ctrl+Alt+D passed via injected key sequence; physical shortcut pending |

Native run: `0758d72` plus the WSLg socket check and extension tests, `Linux 7.0.0-44-generic` (`x86_64`), Pi 1.8.0, PipeWire 1.6.2. The TUI smoke check used a pseudo-terminal (`TERM=xterm-256color`) and a simulated helper; it did not open the microphone or submit a prompt. The software-only inference check used an eSpeak NG English sample and a human Norwegian sample (Google FLEURS `nb_no`, test row 1). A synthetic eSpeak NG Norwegian sample failed auto-detection; that result does not establish how live speech will behave.
