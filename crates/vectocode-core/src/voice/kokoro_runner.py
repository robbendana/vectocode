"""Bundled isolated Hi-Fi Kokoro-ONNX worker (Kokoro 1.0 int8, 24 kHz CPU, EN + ES).

Invoked by packs.rs inside a per-user isolated virtual environment under
<data_dir>/speech-v1/kokoro-hq. Only install() accesses the network, strictly
over HTTPS to verified hosts, and both model weights are SHA-256 verified before
loading. Neither prompts nor audio are persisted to disk.
"""
import array
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import urllib.request
from urllib.parse import urlsplit
import venv

UNSUPPORTED, FETCH, CORRUPT, INPUT, ENGINE, DISK = range(65, 71)
CHUNK = 1024 * 1024
MAX_SPEECH_CHUNK_CHARS = 360

MODEL_FILES = {
    "kokoro-v1.0.int8.onnx": {
        "url": "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/kokoro-v1.0.int8.onnx",
        "sha256": "6e742170d309016e5891a994e1ce1559c702a2ccd0075e67ef7157974f6406cb",
        "max_size": 140 * CHUNK,
    },
    "voices-v1.0.bin": {
        "url": "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/voices-v1.0.bin",
        "sha256": "bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d",
        "max_size": 40 * CHUNK,
    },
}

PINNED_REQUIREMENTS = [
    "attrs==26.1.0",
    "cloudpickle==3.1.2",
    "dlinfo==2.0.0",
    "espeakng-loader==0.2.4",
    "flatbuffers==25.12.19",
    "joblib==1.6.0",
    "kokoro-onnx==0.6.1",
    "numpy==2.5.5",
    "onnxruntime==1.32.0",
    "packaging==26.3",
    "phonemizer==3.6.0",
    "protobuf==7.36.2",
    "typing-extensions==4.16.0",
]

ALLOWED_VOICES = {
    "af_heart": "en-us",
    "af_bella": "en-us",
    "af_nicole": "en-us",
    "af_sarah": "en-us",
    "am_adam": "en-us",
    "am_michael": "en-us",
    "am_onyx": "en-us",
    "ef_dora": "es",
}


def require(condition, code=CORRUPT):
    if not condition:
        raise SystemExit(code)


def sanitize_speech_text(text):
    """Normalize punctuation so phonemizers never drop or fuse words on dashes or quotes."""
    if not text:
        return ""
    s = str(text)
    s = s.replace("\u2014", ", ").replace("\u2013", ", ").replace("\u2012", ", ")
    s = re.sub(r"\s+--\s+", ", ", s)
    s = s.replace("\u2026", "...")
    s = s.replace("\u2019", "'").replace("\u2018", "'")
    s = s.replace("\u201c", " ").replace("\u201d", " ").replace('"', " ")
    s = s.replace("\u00ab", " ").replace("\u00bb", " ")
    # Strip markdown formatting markers and standalone quotes around words while keeping contractions.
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

    def split_long_sentence(sentence, limit):
        if len(sentence) <= limit:
            return [sentence]
        clauses = re.split(r"(?<=[,;:])\s+", sentence)
        if len(clauses) > 1:
            out = []
            for group in pack(clauses, limit):
                if len(group) <= limit:
                    out.append(group)
                else:
                    out.extend(split_by_words(group, limit))
            return out
        return split_by_words(sentence, limit)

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
    """Constant studio loudness: gentle peak limiter (> 0.95) + 6ms cosine fade, zero upward pumping."""
    buf = list(samples)
    n = len(buf)
    if n == 0:
        return array.array("h")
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


def digest_file(path):
    require(path.is_file() and not path.is_symlink())
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(CHUNK), b""):
            digest.update(block)
    return digest.hexdigest()


def verify_model_files(dest):
    model_dir = dest / "model"
    require(model_dir.is_dir() and not model_dir.is_symlink())
    for name, spec in MODEL_FILES.items():
        path = model_dir / name
        require(path.is_file() and not path.is_symlink())
        require(path.stat().st_size <= spec["max_size"])
        require(digest_file(path) == spec["sha256"])


def venv_python(dest):
    if os.name == "nt":
        return dest / "venv" / "Scripts" / "python.exe"
    return dest / "venv" / "bin" / "python"


def install(dest):
    require(shutil.disk_usage(dest).free > 500 * CHUNK, DISK)
    model_dir = dest / "model"
    model_dir.mkdir(parents=True, exist_ok=True)

    class HTTPSRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            url = urlsplit(newurl)
            require(
                url.scheme == "https"
                and url.netloc
                in {
                    "github.com",
                    "release-assets.githubusercontent.com",
                    "objects.githubusercontent.com",
                },
                FETCH,
            )
            return super().redirect_request(req, fp, code, msg, headers, newurl)

    opener = urllib.request.build_opener(HTTPSRedirect())
    for name, spec in MODEL_FILES.items():
        target = model_dir / name
        total = 0
        try:
            with opener.open(spec["url"], timeout=60) as response, target.open("xb") as f:
                for block in iter(lambda: response.read(CHUNK), b""):
                    total += len(block)
                    require(total <= spec["max_size"], CORRUPT)
                    f.write(block)
        except OSError as exc:
            raise SystemExit(DISK if exc.errno == 28 else FETCH) from None
        require(digest_file(target) == spec["sha256"], CORRUPT)

    venv_dir = dest / "venv"
    venv.EnvBuilder(with_pip=True, clear=True).create(str(venv_dir))
    py = venv_python(dest)
    require(py.is_file(), ENGINE)
    cmd = [
        str(py),
        "-m",
        "pip",
        "install",
        "--no-input",
        "--disable-pip-version-check",
        "--no-cache-dir",
        *PINNED_REQUIREMENTS,
    ]
    res = subprocess.run(
        cmd,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if res.returncode != 0:
        detail = _summarize_stderr(res.stderr or res.stdout)
        if detail:
            sys.stderr.write(f"pip install failed: {detail}\n")
            sys.stderr.flush()
        raise SystemExit(FETCH)

    # Warm-verify inside the freshly created isolated venv before completing install.
    verify_code = (
        "import json, sys; from kokoro_onnx import Kokoro; "
        "c = json.loads(sys.stdin.read()); "
        "t = Kokoro(c['m'], c['v']); "
        "a, r = t.create('Ready.', voice='af_heart', speed=1.0, lang='en-us'); "
        "assert len(a) > 0 and r in (22050, 24000)"
    )
    verify_in = json.dumps(
        {
            "m": str(model_dir / "kokoro-v1.0.int8.onnx"),
            "v": str(model_dir / "voices-v1.0.bin"),
        }
    )
    check = subprocess.run(
        [str(py), "-B", "-c", verify_code],
        input=verify_in,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if check.returncode != 0:
        detail = _summarize_stderr(check.stderr or check.stdout)
        if detail:
            sys.stderr.write(f"kokoro-onnx verify failed: {detail}\n")
            sys.stderr.flush()
        raise SystemExit(ENGINE)


def _summarize_stderr(raw):
    if not raw:
        return ""
    lines = [line.strip() for line in raw.splitlines() if line.strip()]
    if not lines:
        return ""
    tail = " | ".join(lines[-3:])
    return tail[-320:] if len(tail) > 320 else tail


def _strip_verbatim_prefix(raw):
    text = str(raw or "")
    if text.startswith("\\\\?\\UNC\\") or text.startswith("//?/UNC/"):
        return "\\\\" + text[8:]
    if text.startswith("\\\\?\\") or text.startswith("//?/"):
        return text[4:]
    return text


def synthesize_chunks(tts, text, speaker, lang=None):
    require(speaker in ALLOWED_VOICES, INPUT)
    require(text and len(text) <= 1200, INPUT)
    resolved_lang = (
        "es"
        if (lang == "es" or speaker.startswith(("ef_", "em_", "es_")))
        else ALLOWED_VOICES[speaker]
    )
    combined = []
    for chunk in split_speech_chunks(text, max_chars=MAX_SPEECH_CHUNK_CHARS):
        audio, rate = tts.create(chunk, voice=speaker, speed=1.0, lang=resolved_lang)
        samples = audio.tolist() if hasattr(audio, "tolist") else list(audio)
        require(rate in (22050, 24000) and samples, ENGINE)
        if rate != 24000:
            samples = resample_to_24k(samples, rate)
        require(len(combined) + len(samples) <= 8 * CHUNK, ENGINE)
        combined.extend(samples)
    out = polish_pcm_samples(combined, 24000)
    require(out and any(out), ENGINE)
    return out.tobytes()


def run():
    cfg = json.loads(sys.stdin.buffer.readline(65536))
    action = cfg["action"]
    dest = Path(_strip_verbatim_prefix(cfg["root"]))
    require(dest.is_dir() and not dest.is_symlink())
    if action == "install":
        install(dest)
        return

    verify_model_files(dest)
    out = sys.stdout.buffer
    # Keep stdout strictly reserved for the length-prefixed PCM protocol.
    sys.stdout = sys.stderr
    from kokoro_onnx import Kokoro

    model_dir = dest / "model"
    tts = Kokoro(
        str(model_dir / "kokoro-v1.0.int8.onnx"),
        str(model_dir / "voices-v1.0.bin"),
    )
    if action == "verify":
        pcm = synthesize_chunks(tts, "Ready.", "af_heart", "en-us")
        require(len(pcm) > 0, ENGINE)
        return
    if action == "reader":
        tts.create("Ready.", voice="af_heart", speed=1.0, lang="en-us")
        while line := sys.stdin.buffer.readline(16384):
            data = json.loads(line)
            speaker = data["speaker"]
            text = data.get("text") or ""
            lang = data.get("lang")
            require(speaker in ALLOWED_VOICES, INPUT)
            pcm = synthesize_chunks(tts, text, speaker, lang) if text else b""
            out.write(len(pcm).to_bytes(4, "little"))
            out.write(pcm)
            out.flush()
        return
    if action == "synthesize":
        speaker = cfg["speaker"]
        text = sys.stdin.buffer.read().decode()
        pcm = synthesize_chunks(tts, text, speaker, cfg.get("lang"))
        out.write(pcm)
        out.flush()
        return
    raise SystemExit(INPUT)


if __name__ == "__main__":
    try:
        run()
    except SystemExit:
        raise
    except OSError as error:
        detail = f"{type(error).__name__}: {error}"[:320]
        sys.stderr.write(detail + "\n")
        sys.stderr.flush()
        raise SystemExit(DISK if error.errno == 28 else ENGINE) from None
    except Exception as error:
        detail = f"{type(error).__name__}: {error}"[:320]
        sys.stderr.write(detail + "\n")
        sys.stderr.flush()
        raise SystemExit(ENGINE) from None
