# VectoCode voice on Windows

**Windows hardware verification is still open.** The browser checks use the working app with synthetic audio, model outputs and local API responses. They can verify which request is made and what the app displays. They cannot verify a headset, speech quality, driver latency, a real model response or a paid account.

[Open the offline Windows checklist](../../tests/windows-voice.html) · [Voice settings](../platinum/settings/voice.png) · [Local setup](../LOCAL-TOOLS.md)

## First run without a speech key

1. Open an isolated scratch project. Choose a compatible local chat model and check its permissions and connectors in Context. Speech and the chat model are separate choices. A cloud chat model may receive the transcribed request and charge for inference.
2. Open **Settings → Voice → Check microphone and speakers**. Play the tone, then test the microphone. Allow access only when ready. Check that the meter moves and the input turns off. If blocked, check Windows **Settings → Privacy & security → Microphone** and **System → Sound**.
3. In **Local speech**, select local packs. Use 64-bit CPython 3.10–3.14 on PATH. Windows ARM64 needs 3.11 or later. Leave 450 MiB free during setup. The one-time install downloads models and their runtime. Verify Whisper and Kokoro separately. Use a local HTTP speech service only if deliberately configured.
4. Keep local dictation enabled. To hear responses in normal chat, turn on **Read replies aloud after dictation**. Dictate “Please count to four,” edit “four” to “three” and send. The final answer should play once. Stop reading, replace a draft entirely by typing, switch chats and replay an old chat to check that none starts another reading.
5. To test a live conversation, choose the local Whisper and Kokoro provider. Start voice, mute the microphone and then mute the speaker separately. Change speed and speaker, listen to the next answer, and end voice. Confirm capture stops and the transcript belongs to the starting chat.

## Hands-free corrections

[Open the four-step walkthrough](../platinum/README.md) · [Compare versions](../platinum/examples/compare.png) · [Check the thinner edge](../platinum/examples/voice-region.png)

With a supported local speech setup and a compatible model, start a live call. Say “Create a wireframe for my landing page with a photo above the headline.” Wait for the version to appear and for **Listening locally**. Say “Move the headline above the photo.” Compare v2 to v1. Place a pin on an edge and say “Make this edge thinner.” A new version should appear for the same design. Say “Pause review” when done.

The automatic path is for pending, editable HTML mockups rendered in the original chat and working copy. It supports compatible local or Ollama chat models and Claude. Careful mode blocks these requests. An unsupported model, a managed policy conflict or a failed preview prevents a change. Mockups are static and use placeholders for photos. It borrows an already active stream. During review, Whisper handles corrections locally. Accepted final adjustment instructions go to the selected model with the current HTML and optional mark. A connected model may receive that content and incur usage. Other assets support editable voice notes. To keep an instruction as a draft, use the note microphone. Review never approves or publishes a result by voice. Changing the target during transcription should discard the phrase. Closing review or stopping corrections leaves the live microphone muted until explicitly resumed.

When local Whisper is unavailable, review mutes the call and asks you to set it up. A browser-only speech fallback cannot supply the existing raw audio stream. Live cloud connections require their own account, permission and provider-specific checks. Verification of a key's presence cannot establish provider availability. Cloud voice and device checks remain separate optional runs.

## Evidence and repeatability

The walkthrough uses real app screenshots with illustrative model output. It was checked at 1536, 1024 and 390 pixels wide, including full-size view and Escape to close. The offline checklist exports 25 self-reported results. It does not record audio or contact VectoCode. Choose **Windows desktop app** only on the installed app with real devices. Use **Skipped** for unavailable checks. The exported file includes no text entry, project identity or credentials.

From a checkout with the UI built and Python Playwright and Chromium installed, run `python tests/ui-workflows.py -v -k voice -k dictation`. Use `VECTOCODE_UI_DIST` for a separate build. The mock routes prevent paid calls. The wireframe scenarios verify final-only processing, one active synthetic capture, selected-area targeting, duplicate suppression, no auto-approval, stale target cancellation and manual edits.

## Existing setups

Saved Whisper and Piper HTTP settings remain available. Their endpoints and voice names are separate from the built-in Kokoro voice. The server preserves older custom HTTP setups. The settings speed control and in-call picker both remain because they serve different interactions. Cleanup removed unused handlers, imports and inactive styling. No real profile was opened or migrated for this test.
