# Verify dictation on desktop Linux and WSLg

## Goals and scope

Verify that the same installer and Pi extension work on native desktop Linux and Windows WSL2 with WSLg. Use the current machine in both boot environments: Ubuntu under WSL2 and the installed native Linux distribution. This keeps the microphone hardware constant; record distro and audio-server differences rather than assuming the environments match. WSL without WSLg, broad distro/architecture coverage, and new audio backends are out of scope for this first pass.

## Approach and trade-offs

- Keep the existing CPAL/ALSA capture path. On desktop Linux, use the system default microphone and leave the helper's audio environment unchanged. On WSLg, use the existing helper-only PulseAudio configuration when the WSLg socket is present and preserve explicit user overrides. Test both environment branches without relying on the test machine's audio setup.
- Separate software checks from microphone checks. On a native Linux runner or clean VM, run the Rust and Pi suites, build and verify a real scratch install, and exercise offline English and Norwegian inference with WAV fixtures supplied for the run. Repeat on WSLg. A Linux container running under WSL may help check dependencies, but does not verify native Linux audio routing.
- Run a short live Pi test on each platform. For desktop Linux, prefer a typical PipeWire desktop with a real microphone; a VM can verify its guest audio path if it has an exposed mic, but does not prove host audio routing. Existing fixtures and the staged helper smoke test do not open a microphone. Do not replace ALSA with a new backend unless a live failure shows the current approach cannot support the default input reliably.

## Acceptance criteria

1. On both platforms, the installer builds and stages a working helper, registers the extension without losing existing Pi settings, and loads from a fresh Pi session outside the checkout.
2. Automated checks pass and the real local decoder recognizes the English and Norwegian fixture phrases on both platforms. Tests cover desktop audio environment passthrough, WSLg defaults, and explicit overrides.
3. On each platform, start dictation with `/dictate`, confirm `Recording`, and stop via Enter or a supported shortcut. Dictate in English and Norwegian from an existing draft; the transcript appends without submitting. Esc cancels without changing the draft. Verify at least one advertised start shortcut and record any terminal-specific conflicts separately from audio failures.
4. The README distinguishes desktop Linux prerequisites from WSLg-specific prerequisites and troubleshooting confirmed during testing. Record what was tested and mark unavailable hardware checks as unverified rather than inferring success.

## Initial evidence and open question

In the current Ubuntu WSL2 checkout, the WSLg socket exists. The Rust, Pi extension, and installer suites passed, and both speech fixtures passed using the local model. This does not establish that the live microphone works here or that any checks pass on non-WSL Linux.

The current machine can reboot into native Linux, so no VM is needed. Check WSLg live before rebooting, then repeat with the same microphone on native Linux. Record the native distro and audio server after reboot. Use checkout source on both sides, but build and install independently; do not reuse the WSL build or install on native Linux. The main risk is that CPAL's default ALSA input does not match the desktop's selected microphone, or WSLg gets silence because Windows denies microphone access.
