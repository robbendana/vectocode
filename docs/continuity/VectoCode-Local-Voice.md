# Local voice verification

## Speech packs

1. Install a trusted standard 64-bit CPython on the system PATH. Supported builds are 3.10 through 3.14, starting at 3.11 on Windows ARM64. Restart the desktop app if you changed PATH. Allow 650 MiB free to install both packs.
2. In **Settings → Voice → Local speech**, choose **Local packs**. Leave **Keep dictation local** enabled. Choose **Install** beside Whisper, check the download notice and confirm. For dictation alone, stop here.
3. To hear replies, install Kokoro, choose a voice and turn on **Read replies aloud after dictation**. Dictate a message into the normal composer. Review the text and send it. VectoCode reads the final answer once for that dictated turn. Typed prompts and live calls keep their own behavior.
4. **Verify** checks the installed files and exercises each engine offline. If verification fails, check free space and the supported Python version, then remove and reinstall the affected pack. **Remove** acts only on the selected local pack. End an active voice session before changing its setup.

Local speech needs no provider key. The chat model still receives text you choose to send, and its normal pricing and permissions apply. Browser dictation, when explicitly enabled, may send audio online. A missing or damaged pack stops local speech with an error. It never authorizes a cloud fallback.

### Downloads and compatibility

Only **Install** retrieves files. The app uses private pack directories and the standard Python runtime. It leaves the global Python environment alone. The two model archives total about 249 MB. Platform-specific runtime files bring the maximum combined download to 292 MB. Each installation checks for 450 MiB of free working space.

| Component | Source and purpose |
| --- | --- |
| Whisper tiny | [sherpa-onnx ASR models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models), multilingual transcription |
| Kokoro int8 v1.0 | [sherpa-onnx TTS models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models), US English synthesis |
| Runtime | [sherpa-onnx](https://pypi.org/project/sherpa-onnx/2.0.4/) and [sherpa-onnx-core](https://pypi.org/project/sherpa-onnx-core/2.0.4/) 2.0.4 wheels |

The manifest in `crates/vectocode-core/src/voice/speech.lock.json` pins source files and SHA-256 hashes. Supported wheel combinations cover x64 and ARM64 on Linux, macOS and Windows. This requires a compatible system Python and operating system. Availability of a wheel alone does not guarantee the machine can load it. Run **Verify** on the target computer. No weights are bundled in the desktop application.

Whisper accepts mono PCM16 WAV at 8–48 kHz, with up to 120 seconds per clip and a separate request size limit. It processes long clips in short sections. Review names, file paths and any wording near a section boundary. Kokoro supplies a 24 kHz mono WAV in US English with Heart as the initial voice. The local catalog also includes Bella, Nicole, Sarah, Adam, Michael and Onyx. The synthesis endpoint accepts up to 1,200 characters per request. Spanish synthesis is unavailable in this pack. CPU speed affects latency.

Existing loopback server users can keep **Local servers** with Whisper and Piper or their own Kokoro endpoint. Pack voice selection is stored separately from either server voice. A server can have its own network policy. Use a trusted server configured for offline use when privacy is required.

### License and verification notes

Review the upstream notices before distributing any runtime or weights. [Whisper](https://github.com/openai/whisper/blob/main/LICENSE) and [ONNX Runtime](https://github.com/microsoft/onnxruntime/blob/main/LICENSE) use MIT terms. [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) and [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) publish Apache 2.0 terms. [eSpeak NG](https://github.com/espeak-ng/espeak-ng/blob/master/COPYING) has GPL terms. Model, voice, phonemizer and linked runtime licensing should be checked together before any redistribution.

A Linux x64 check with Python 3.12, networking disabled and the pinned packs installed synthesized a synthetic sentence using Heart. Whisper transcribed it as “Open the project and check the latest build.” No microphone, account or private audio was used. Engine verification, silent input, damaged files, failed installation cleanup and repair were exercised. This check did not validate all speakers, real microphone hardware, live providers or native macOS and Windows builds. For reproducible offline installer fixtures, run `python3 -B tests/voice-packs.py`.
