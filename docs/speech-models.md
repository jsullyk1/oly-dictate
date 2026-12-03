# Native speech model and licensing

oly-dictation uses the sherpa-onnx export of multilingual Whisper `small`, with
INT8 ONNX encoder/decoder weights. Setup verifies the pinned release archive
with SHA-256. The 610 MiB archive also contains unused float models. Inference
runs on the CPU with up to four threads, greedy decoding, and cached sessions.

OpenAI Whisper weights use MIT; sherpa-onnx is Apache-2.0 and ONNX Runtime is MIT.
See the [Sherpa Whisper exports](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models).

## Runtime distribution caveat

The helper links the pinned sherpa-onnx 1.13.8 shared runtime and checks the
loaded ABI. The project no longer uses speech synthesis or downloads voice
models. Before redistributing the upstream shared libraries, review the notices
and obligations for all components included in those libraries, even unused
ones, as well as for the model data. Downloaded models, archives and native
artifacts are ignored by Git.

## Dictation behavior

Whisper runs offline on a finished clip. By default it detects the language and
accepts English and Norwegian (including `nn`). Try `/dictate en` or `/dictate no`
if detection is unreliable. The adapter filters near-digital silence and adds
short trailing silence to avoid this runtime's output-token cap. Longer clips
split near a quiet boundary to fit the encoder. Esc discards a pending result,
even if an in-progress native decode needs to finish in the background.

The native smoke tests use WAV files to check recognition without a microphone.
Review dictation before sending, especially code and filenames.
