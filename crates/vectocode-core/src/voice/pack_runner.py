"""Bundled isolated worker, invoked as python -I -S -B -c by packs.rs.

Only install() uses the network. stdin carries the application's embedded lock,
then a recording or text. Neither recordings nor prompts are persisted.
"""
import array
import hashlib
import io
import json
import math
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import sys
import wave
import zipfile

# Only these exit codes are rendered. Native diagnostics can contain input text.
UNSUPPORTED, FETCH, CORRUPT, INPUT, ENGINE, DISK = range(65, 71)
CHUNK = 1024 * 1024
MAX_SPEECH_CHUNK_CHARS = 360


def cpu_threads():
    return max(2, min(4, os.cpu_count() or 2))


def sanitize_speech_text(text):
    """Normalize punctuation so sherpa-onnx never drops words on dashes or quotes."""
    if not text:
        return ""
    s = str(text)
    s = s.replace("\u2014", ", ").replace("\u2013", ", ").replace("\u2012", ", ")
    s = re.sub(r"\s+--\s+", ", ", s)
    s = s.replace("\u2026", "...")
    s = s.replace("\u2019", "'").replace("\u2018", "'")
    s = s.replace("\u201c", " ").replace("\u201d", " ").replace('"', " ")
    s = s.replace("\u00ab", " ").replace("\u00bb", " ")
    s = re.sub(r"[`*_~]+", " ", s)
    s = re.sub(r"(^|[\s(\[{,;:!?])'+", r"\1", s)
    s = re.sub(r"'+($|[\s)\]},;:.!?])", r"\1", s)
    s = re.sub(r"\s+([,.;:!?])", r"\1", s)
    s = re.sub(r",\s*,+", ", ", s)
    return re.sub(r"\s+", " ", s).strip()


def split_speech_chunks(text, max_chars=MAX_SPEECH_CHUNK_CHARS):
    clean = sanitize_speech_text(text)
    if not clean:
        return []
    if len(clean) <= max_chars:
        return [clean]

    def pack(units, limit):
        packed = []
        current = ""
        for unit in units:
            piece = unit.strip()
            if not piece:
                continue
            if not current:
                current = piece
            elif len(current) + 1 + len(piece) <= limit:
                current = current + " " + piece
            else:
                packed.append(current)
                current = piece
        if current:
            packed.append(current)
        return packed

    def split_long_sentence(sentence, limit):
        if len(sentence) <= limit:
            return [sentence]
        clauses = re.split(r"(?<=[,;:\u2014])\s+", sentence)
        if len(clauses) > 1:
            out = []
            for group in pack(clauses, limit):
                if len(group) <= limit:
                    out.append(group)
                else:
                    out.extend(split_by_words(group, limit))
            return out
        return split_by_words(sentence, limit)

    def split_by_words(segment, limit):
        words = segment.split()
        out = []
        cur = ""
        for w in words:
            if not cur:
                cur = w
            elif len(cur) + 1 + len(w) <= limit:
                cur = cur + " " + w
            else:
                out.append(cur)
                cur = w
        if cur:
            out.append(cur)
        return out

    sentences = re.split(r"(?<=[.!?])\s+", clean)
    normalized = []
    for sent in sentences:
        normalized.extend(split_long_sentence(sent.strip(), max_chars))
    return pack(normalized, max_chars)


def resample_to_24k(samples, src_rate):
    if src_rate == 24000 or not samples:
        return list(samples)
    n = len(samples)
    count = max(1, (n * 24000) // src_rate)
    scale = src_rate / 24000.0
    out = [0.0] * count
    last = n - 1
    for i in range(count):
        x = i * scale
        idx = int(x)
        t = x - idx
        p0 = samples[idx - 1 if idx > 0 else 0]
        p1 = samples[idx if idx < n else last]
        p2 = samples[idx + 1 if idx + 1 < n else last]
        p3 = samples[idx + 2 if idx + 2 < n else last]
        t2 = t * t
        t3 = t2 * t
        out[i] = 0.5 * (
            (2.0 * p1)
            + (-p0 + p2) * t
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3
        )
    return out


def polish_pcm_samples(samples, sample_rate=24000):
    buf = list(samples)
    n = len(buf)
    if n == 0:
        return array.array("h")
    # Constant studio loudness: limit hot peaks > 0.95 with zero upward gain pumping.
    peak = max(abs(x) for x in buf)
    if peak > 0.95:
        gain = 0.95 / peak
        buf = [x * gain for x in buf]

    fade = min(int(sample_rate * 0.006), n // 4)
    if fade > 1:
        pi_over_fade = math.pi / fade
        for i in range(fade):
            w = 0.5 * (1.0 - math.cos(pi_over_fade * i))
            buf[i] *= w
            buf[n - 1 - i] *= w

    pcm = array.array("h")
    pcm.extend(
        max(-32768, min(32767, int(round(max(-1.0, min(1.0, s)) * 32767.0))))
        for s in buf
    )
    return pcm


def require(condition, code=CORRUPT):
    if not condition:
        raise SystemExit(code)


def wheels(lock):
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "aarch64": "arm64"}.get(machine, machine)
    abi = "%d%d" % sys.version_info[:2]
    target = lock["platforms"].get(sys.platform + "-" + arch, {})
    require(sys.implementation.name == "cpython" and sys.maxsize > 2**32
            and "t" not in getattr(sys, "abiflags", "") and abi in target, UNSUPPORTED)
    return {"core.whl": target["core"], "binding.whl": target[abi]}


def digest_file(path):
    require(path.is_file() and not path.is_symlink())
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(CHUNK), b""):
            digest.update(block)
    return digest.digest()


def verify_file(path, spec):
    require(path.is_file() and path.stat().st_size == spec["size"])
    require(digest_file(path).hex() == spec["sha256"])


def verify_model(model, spec):
    # Stable across OS directory ordering and file metadata changes.
    require(model.is_dir() and not model.is_symlink())
    tree = hashlib.sha256()
    entries = sorted(model.rglob("*"), key=lambda p: p.relative_to(model).as_posix())
    require(len(entries) < 1000)
    total = 0
    for path in entries:
        require(not path.is_symlink())
        if path.is_dir():
            continue
        total += path.stat().st_size
        require(total <= 200 * CHUNK)
        tree.update(path.relative_to(model).as_posix().encode() + b"\0")
        tree.update(digest_file(path))
    require(tree.hexdigest() == spec["modelDigest"])


def child(root, name):
    relative = PurePosixPath(name)
    require(relative.parts and not relative.is_absolute() and ".." not in relative.parts
            and ":" not in name and "\\" not in name)
    path = root.joinpath(*relative.parts)
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def install(pack, dest, runtime, model):
    # No untrusted registry queries, install scripts or global Python changes.
    import tarfile
    import urllib.request
    from urllib.parse import urlsplit

    class HTTPSRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            url = urlsplit(newurl)
            require(url.scheme == "https" and url.netloc in {
                "github.com", "release-assets.githubusercontent.com",
                "objects.githubusercontent.com", "files.pythonhosted.org",
            }, FETCH)
            return super().redirect_request(req, fp, code, msg, headers, newurl)

    opener = urllib.request.build_opener(HTTPSRedirect())

    def download(spec, path):
        total = 0
        try:
            with opener.open(spec["url"], timeout=45) as response, path.open("xb") as f:
                for block in iter(lambda: response.read(CHUNK), b""):
                    total += len(block)
                    require(total <= spec["size"])
                    f.write(block)
        except OSError as exc:
            raise SystemExit(DISK if exc.errno == 28 else FETCH) from None
        verify_file(path, spec)

    require(shutil.disk_usage(dest).free > 450 * CHUNK, DISK)
    for name, spec in runtime.items():
        download(spec, dest / name)
    archive = Path("model.bz2")
    download(model, archive)
    prefix = model["url"].rsplit("/", 1)[-1].removesuffix(".tar.bz2") + "/"
    allowed = {
        "whisper": {"tiny-encoder.int8.onnx", "tiny-decoder.int8.onnx", "tiny-tokens.txt"},
        "kitten": {"model.int8.onnx", "tokens.txt", "voices.bin", "README.md", "LICENSE"},
        "piper": {"es_MX-claude-high.onnx", "es_MX-claude-high.onnx.json", "tokens.txt", "MODEL_CARD"},
        "kokoro": {"model.int8.onnx", "tokens.txt", "voices.bin", "lexicon-us-en.txt",
                   "README.md", "LICENSE"},
    }[pack]
    with tarfile.open(archive, "r|bz2") as bundle:
        for item in bundle:
            if not item.isfile() or not item.name.startswith(prefix):
                continue
            name = item.name[len(prefix):]
            if name in allowed or (pack != "whisper" and name.startswith("espeak-ng-data/")):
                with bundle.extractfile(item) as src, child(dest / "model", name).open("xb") as out:
                    shutil.copyfileobj(src, out, CHUNK)
    archive.unlink()


def load_runtime(dest, runtime):
    # Only load libraries extracted from the exact locked wheels for this ABI.
    # Their temporary directory is removed by the desktop after process exit.
    libs = Path.cwd() / "runtime"
    libs.mkdir()
    for name, spec in runtime.items():
        wheel = dest / name
        verify_file(wheel, spec)
        with zipfile.ZipFile(wheel) as archive:
            for entry in archive.infolist():
                if not entry.is_dir():
                    with archive.open(entry) as src, child(libs, entry.filename).open("xb") as out:
                        shutil.copyfileobj(src, out, CHUNK)
    sys.path.insert(0, str(libs))
    if os.name == "nt":
        with os.add_dll_directory(str(libs / "sherpa_onnx" / "lib")):
            import sherpa_onnx
    else:
        import sherpa_onnx
    return sherpa_onnx


def transcribe(engine, model, wav):
    if wav is not None:
        try:
            with wave.open(io.BytesIO(wav), "rb") as recording:
                rate, count = recording.getframerate(), recording.getnframes()
                require(recording.getsampwidth() == 2 and recording.getnchannels() == 1
                        and 8000 <= rate <= 48000 and 0 < count <= 120 * rate, INPUT)
                data = recording.readframes(count)
                require(len(data) == count * 2, INPUT)
                pcm = array.array("h", data)
        except (EOFError, wave.Error, ValueError):
            raise SystemExit(INPUT) from None
        if max(map(abs, pcm)) < 32:
            return b""
    recognizer = engine.OfflineRecognizer.from_whisper(
        encoder=str(model / "tiny-encoder.int8.onnx"),
        decoder=str(model / "tiny-decoder.int8.onnx"),
        tokens=str(model / "tiny-tokens.txt"), language="", task="transcribe",
        provider="cpu", num_threads=cpu_threads())
    if wav is None:
        # Exercise the decoder during offline verification without recording.
        rate, pcm = 16000, array.array("h", [0]) * 16000
    parts = []
    for start in range(0, len(pcm), 25 * rate):
        stream = recognizer.create_stream()
        stream.accept_waveform(rate, [x / 32768 for x in pcm[start:start + 25 * rate]])
        recognizer.decode_stream(stream)
        text = stream.result.text.strip()
        if text and text.lower() not in {"[music]", "[silence]", "[blank_audio]"}:
            parts.append(text)
    return " ".join(parts).encode() if wav is not None else b""


def make_speaker(engine, model, pack):
    shared = dict(tokens=str(model / "tokens.txt"), data_dir=str(model / "espeak-ng-data"))
    if pack == "piper":
        opts = dict(vits=engine.OfflineTtsVitsModelConfig(
            model=str(model / "es_MX-claude-high.onnx"), **shared))
    else:
        shared.update(model=str(model / "model.int8.onnx"), voices=str(model / "voices.bin"))
        if pack == "kitten":
            opts = dict(kitten=engine.OfflineTtsKittenModelConfig(**shared))
        else:
            opts = dict(kokoro=engine.OfflineTtsKokoroModelConfig(
                lexicon=str(model / "lexicon-us-en.txt"), lang="en-us", **shared))
    speaker = engine.OfflineTts(engine.OfflineTtsConfig(
        model=engine.OfflineTtsModelConfig(**opts, num_threads=cpu_threads(), provider="cpu"),
        max_num_sentences=1))
    return speaker


def speak(engine, model, text, sid, pack, speaker=None):
    if speaker is None:
        speaker = make_speaker(engine, model, pack)
    require(0 <= sid < speaker.num_speakers, INPUT)
    require(text and len(text) <= 1200, INPUT)
    combined = []
    for chunk in split_speech_chunks(text, max_chars=MAX_SPEECH_CHUNK_CHARS):
        sound = speaker.generate(chunk, sid=sid, speed=1.0)
        samples = sound.samples
        require(sound.sample_rate in (22050, 24000) and samples, ENGINE)
        # The desktop plays 24 kHz PCM. Use cubic resampling for 22.05 kHz voices.
        if sound.sample_rate != 24000:
            est_count = max(1, (len(samples) * 24000) // sound.sample_rate)
            require(len(combined) + est_count <= 8 * CHUNK, ENGINE)
            samples = resample_to_24k(samples, sound.sample_rate)
        require(len(combined) + len(samples) <= 8 * CHUNK, ENGINE)
        combined.extend(samples)
    out = polish_pcm_samples(combined, 24000)
    require(out and any(out), ENGINE)
    return out.tobytes()


def run():
    cfg = json.loads(sys.stdin.buffer.readline(65536))
    pack, action = cfg["pack"], cfg["action"]
    lock, dest = cfg["lock"], Path(cfg["root"])
    runtime, spec = wheels(lock), lock["models"][pack]
    require(dest.is_dir() and not dest.is_symlink())
    if action == "install":
        install(pack, dest, runtime, spec)
    verify_model(dest / "model", spec)
    engine = load_runtime(dest, runtime)
    verify = action in {"install", "verify"}
    if action == "reader":
        speaker = make_speaker(engine, dest / "model", pack)
        choices = lock["voices"] if pack == "kokoro" else spec["voices"]
        while line := sys.stdin.buffer.readline(16384):
            data = json.loads(line)
            voice = data["speaker"]
            require(voice in choices, INPUT)
            pcm = speak(engine, dest / "model", data["text"], choices[voice], pack, speaker) if data["text"] else b""
            sys.stdout.buffer.write(len(pcm).to_bytes(4, "little"))
            sys.stdout.buffer.write(pcm)
            sys.stdout.buffer.flush()
        return
    if pack == "whisper":
        require(verify or action == "transcribe", INPUT)
        output = transcribe(engine, dest / "model", None if verify else sys.stdin.buffer.read())
    else:
        require(verify or action == "synthesize", INPUT)
        choices = lock["voices"] if pack == "kokoro" else spec["voices"]
        voice = next(iter(choices)) if verify else cfg["speaker"]
        require(voice in choices, INPUT)
        output = speak(engine, dest / "model", "Ready." if verify else sys.stdin.buffer.read().decode(),
                       choices[voice], pack)
    if not verify:
        sys.stdout.buffer.write(output)


if __name__ == "__main__":
    try:
        run()
    except OSError as error:
        raise SystemExit(DISK if error.errno == 28 else ENGINE) from None
    except Exception:
        raise SystemExit(ENGINE) from None
