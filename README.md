# oly-dictate for Pi

Speak Norwegian or English into Pi's editor using local Whisper. Review the draft and press Enter when you want to send it. The extension never submits a prompt or lets a model open the microphone.

## Run it

You need interactive [Pi](https://pi.dev), a recent Rust toolchain, and a microphone accessible from the machine running Pi. On Debian/Ubuntu, the native build needs `build-essential`, `pkg-config`, and `libasound2-dev`. Setup also uses `curl`, `python3`, `tar`, and `sha256sum`.

On native Linux, dictation uses the default ALSA capture device. Select your microphone in your desktop sound settings before starting Pi.

From the repository root, download the pinned speech runtime and model, then install the extension:

```sh
bash scripts/setup-speech.sh
bash scripts/deploy-pi.sh     # press Enter to install in this project
pi                            # start Pi in the project where you installed dictation
```

`setup-speech.sh` downloads and verifies the sherpa-onnx archive for multilingual Whisper `small` (about 610 MiB). It extracts only the INT8 encoder, INT8 decoder, and token list into `models/sherpa-onnx-whisper-small/` by default. The same model handles English and Norwegian, and transcription runs offline after setup.

On WSLg, install `libasound2-plugins` and launch plain `pi` as above. The extension detects the WSLg PulseAudio socket and configures audio for the dictation helper only, respecting any `PULSE_SERVER` or `ALSA_CONFIG_PATH` you set. No graphical display is required. Verify Windows microphone permissions if WSL receives only silence.

- Tap **Ctrl+Alt+Space** or **Ctrl+Alt+D** to start. Wait for **Recording**, speak, then tap the same shortcut again or press **Enter** to transcribe. English and Norwegian are detected automatically.
- `/dictate` also auto-detects. If it picks the wrong language, especially on short or noisy recordings, use `/dictate en` for English or `/dictate no` for Norwegian. Dictation transcribes in the spoken language; it does not translate.
- Recording caps at 30 seconds. **Esc** cancels without changing the draft. The transcript appends to the draft without sending it. Review it before pressing Enter in the editor.

If your terminal doesn't recognize **Ctrl+Alt+Space**, try **Ctrl+Alt+D**.

Set `OLY_STT_BIN` to an absolute path to use a different helper build, or set `OLY_MODELS_DIR` or `OLY_STT_MODEL_DIR` to an absolute path to override the installed model location.

## Deployment (Linux and WSL)

Both modes build the helper and copy it, its shared libraries, the Whisper model, and the Pi extension. Neither needs `sudo` or depends on the checkout after installation.

With no arguments, the installer asks which scope to use. Press **Enter** for a project-local install in the current directory, or enter `g` for a global install. For noninteractive installs, pass `--local` or `--global` explicitly.

- **Global:** `bash scripts/deploy-pi.sh --global` installs for the current user across projects. It copies the bundle to `${XDG_DATA_HOME:-$HOME/.local/share}/oly-dictation` and registers it in `${PI_CODING_AGENT_DIR:-$HOME/.pi/agent}/settings.json`. It replaces a previous `norsk-dictation` registration in the same data directory without deleting its files.
- **Project-local:** `bash scripts/deploy-pi.sh --local /path/to/project` installs to that project's `.pi/oly-dictation/` and registers it in `.pi/settings.json`, leaving global settings untouched. Omit the project path to target the directory you run the command from. Start Pi in the target project and trust it when prompted. Keep the generated bundle out of version control.

Before installing, the installer checks for a registered copy in the other scope. If found, choose **Uninstall** to switch scopes or press **Enter** to cancel. Without a terminal, a conflicting install always cancels. The old copy stays in place until the replacement is ready; uninstalling a global copy removes it for all projects. For `--global`, the installer checks the current project's local settings, not other projects.

After changing the source, rerun the same install command and restart Pi. To uninstall manually, remove the matching entry from the corresponding `settings.json` file's `extensions` array and delete that install's `oly-dictation` directory. Other settings are preserved.

## How it works

- `src/pi/dictate.ts` owns the interactive UI and spawns one helper lazily per Pi session.
- `src/bin/oly-stt.rs` wraps Rust's CPAL capture (`src/audio.rs`) and cached Whisper (`src/speech.rs`) over JSON lines. Commands are `start`, `stop`, and `cancel`, each with a numeric `id`; `start` takes an optional `language` (`auto`, `norwegian`, or `english`). The helper echoes the ID on progress and terminal events. Standard input closing ends the helper.

Audio stays in memory on the helper host, and no model is downloaded at runtime. After you submit text, it is handled like any other Pi prompt (including provider transmission and session history). See [speech-model and redistribution notes](docs/speech-models.md) before shipping any native binaries or models.

## License

The original oly-dictate code, including the Rust helper, Pi extension, and scripts, is licensed under the [MIT License](LICENSE). Third-party dependencies, native libraries, and model weights retain their own licenses; see the [speech-model and redistribution notes](docs/speech-models.md).

## Checks

```sh
cargo test --locked
node --experimental-test-module-mocks --test tests/pi-dictate.test.mjs  # Node.js 24
python3 -m unittest discover -s tests -p test_deploy.py
OLY_ENGLISH_TEST_WAV=/path/to/english.wav cargo test --locked native_detects_english -- --ignored
OLY_NORWEGIAN_TEST_WAV=/path/to/norwegian.wav cargo test --locked native_detects_norwegian -- --ignored
```

The optional native tests use short mono PCM WAV files you provide, not the microphone. For a manual check, dictate in both languages from an existing draft and confirm the transcript appends without sending the prompt. Cancel once during recording and once during decoding; neither should change the draft.
