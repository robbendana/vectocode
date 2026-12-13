# Local speech and document previews

VectoCode can transcribe speech, read a finished reply and render document pages locally. These are separate capabilities with different prerequisites. The installer never starts from opening a chat or a review.

## Speech packs

1. Install a trusted standard 64-bit CPython on the system PATH. Supported builds are 3.10 through 3.14, starting at 3.11 on Windows ARM64. Restart the desktop app if you changed PATH. Allow 650 MiB for the recommended pair. Additional voices use separate storage.
2. In **Settings → Voice → Local speech**, choose **Local packs**. Leave **Keep dictation local** enabled. Choose **Install** beside Whisper, check the download notice and confirm. For dictation alone, stop here.
3. For the recommended English voice, install Kokoro. Kitten offers a smaller English download and Piper offers Mexican Spanish. Choose a speaker and use Read aloud under any completed reply. For hands-free replies after dictation, turn on **Read replies aloud after dictation**. Dictate a message into the normal composer. Review the text and send it. VectoCode reads the final answer once for that dictated turn. Typed prompts and live calls keep their own behavior.
4. **Verify** checks the installed files and exercises each engine offline. If verification fails, check free space and the supported Python version, then remove and reinstall the affected pack. **Remove** acts only on the selected local pack. End an active voice session before changing its setup.

Local speech needs no provider key. The chat model still receives text you choose to send, and its normal pricing and permissions apply. Browser dictation, when explicitly enabled, may send audio online. A missing or damaged pack stops local speech with an error. It never authorizes a cloud fallback.

### Downloads and compatibility

On first launch choose **Agree and download** to install the selected reader and Whisper together, or **Set up later**. In Settings only **Install** retrieves files. The app uses private pack directories and the standard Python runtime. It leaves the global Python environment alone. The recommended Kokoro and Whisper model archives total about 249 MB. Platform-specific runtime files bring the maximum combined download to 292 MB. Each installation checks for 450 MiB of free working space.

| Component | Source and purpose |
| --- | --- |
| Whisper tiny | [sherpa-onnx ASR models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models), multilingual transcription |
| Kokoro int8 v1.0 | [sherpa-onnx TTS models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models), US English synthesis |
| Kitten Nano 0.8 and Piper es_MX Claude | [Additional pinned assets and voice catalogs](../crates/vectocode-core/src/voice/speech-extra.lock.json) with sherpa-onnx 1.13.8 |
| Whisper and Kokoro runtime | [sherpa-onnx](https://pypi.org/project/sherpa-onnx/2.0.4/) and [sherpa-onnx-core](https://pypi.org/project/sherpa-onnx-core/2.0.4/) 2.0.4 wheels |

The manifest in `crates/vectocode-core/src/voice/speech.lock.json` pins source files and SHA-256 hashes. Supported wheel combinations cover x64 and ARM64 on Linux, macOS and Windows. This requires a compatible system Python and operating system. Availability of a wheel alone does not guarantee the machine can load it. Run **Verify** on the target computer. No weights are bundled in the desktop application.

Whisper accepts mono PCM16 WAV at 8–48 kHz, with up to 120 seconds per clip and a separate request size limit. It processes long clips in short sections. Review names, file paths and any wording near a section boundary. Kokoro supplies a 24 kHz mono WAV in US English with Heart as the initial voice. The local catalog also includes Bella, Nicole, Sarah, Adam, Michael and Onyx. The synthesis endpoint accepts up to 1,200 characters per request. Spanish synthesis is unavailable in this pack. CPU speed affects latency.

Existing loopback server users can keep **Local servers** with Whisper and Piper or their own Kokoro endpoint. Pack voice selection is stored separately from either server voice. A server can have its own network policy. Use a trusted server configured for offline use when privacy is required.

### License and verification notes

Review the upstream notices before distributing any runtime or weights. [Whisper](https://github.com/openai/whisper/blob/main/LICENSE) and [ONNX Runtime](https://github.com/microsoft/onnxruntime/blob/main/LICENSE) use MIT terms. [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) and [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) publish Apache 2.0 terms. [eSpeak NG](https://github.com/espeak-ng/espeak-ng/blob/master/COPYING) has GPL terms. Model, voice, phonemizer and linked runtime licensing should be checked together before any redistribution.

A Linux x64 check with Python 3.12, networking disabled and the pinned packs installed synthesized a synthetic sentence using Heart. Whisper transcribed it as “Open the project and check the latest build.” No microphone, account or private audio was used. Engine verification, silent input, damaged files, failed installation cleanup and repair were exercised. This check did not validate all speakers, real microphone hardware, live providers or native macOS and Windows builds. For reproducible offline installer fixtures, run `python3 -B tests/voice-packs.py`.

## Document and slide previews

Open **Review → Add a review copy**. For a saved item, choose **Open review board**. Enter a physical page or slide number to jump directly to it, including page 31 and later. Use **Compare** to view a previous revision alongside the current one. If the older revision lacks that page, choose a number present in both. Your source file stays unchanged. The engine stores a separate local review copy and its revisions.

| Input | Local requirements | Result |
| --- | --- | --- |
| PDF | Python 3, Bubblewrap and Poppler tools `pdfinfo`, `pdftoppm` and `pdftotext` | Page image and available text |
| Word DOCX and OpenDocument ODT | PDF requirements plus LibreOffice Writer | Static page preview |
| PowerPoint PPTX and OpenDocument ODP | PDF requirements plus LibreOffice Impress | Static slide preview |
| Markdown and plain text | No conversion utilities | Direct text review, up to 1 MiB |

Linux requires an installed `/usr/bin/bwrap` with working unprivileged isolation and the tools above. On Windows, the adapter looks for the installed WSL package and runs the same Linux toolchain in the default WSL 2 distribution. This path requires an existing, configured distribution. It was not tested on Windows. Other systems, including native macOS, can import static page images instead. The engine never installs or starts a setup wizard for missing tools.

Only a validated extension and the supplied bytes enter a disposable Linux sandbox. It has no project or home directory mounts and no network access. Office macros are disabled. The converter rejects unsafe packages, including active content, external resources and embedded objects. Encrypted or malformed files, old binary Office formats, macro-enabled documents and oversized packages can fail. Export an unencrypted static PDF or page images from a trusted application to continue.

Page numbering starts at one and refers to the physical order. The app requests one preview at a time. The converter accepts windows of 1–12 pages and reports the actual document length. This is a limit on work per request, independent of the total page count. An Office document may require a full layout pass before rendering a requested page. Complex files can take longer or exceed the time limit. Fonts and pagination can differ from the authoring application. Animations, embedded media and OCR are unavailable in static previews.

- Binary uploads are limited to 24 MiB. An expanded Office package is limited to 96 MiB, 2,500 entries and 16 MiB per XML part.
- Each conversion uses up to 192 MiB of temporary storage with an 80-second execution deadline. A preview window allows up to 30 MiB of PNG data. Images have a maximum side of 1,600 pixels. Text extraction is capped at 32,768 UTF-8 bytes per page.
- Side-by-side comparisons serialize conversion work. If another request is queued, wait for the existing preview to finish and retry.

Linux tests rendered synthetic PDF, DOCX, PPTX, ODT and ODP files with real tools. They checked page counts, nonempty images and text. A 31-page PDF, a 77-page PDF, a 40-page DOCX and a 40-slide PPTX covered direct jumps to page 31, a range starting at 29 and the final two pages. Invalid page requests and Office fixtures with active or linked content were rejected. A scanned page can display correctly without extractable text.
