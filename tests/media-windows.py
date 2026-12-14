"""Offline media route test. Requires local ffmpeg and ffprobe, no accounts or voice downloads."""
import base64
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import wave
from tempfile import TemporaryDirectory
from urllib.error import HTTPError
from urllib.request import Request, urlopen

engine = runpy.run_path(str(Path(__file__).with_name("engine-recovery.py")))
Fixture = engine["Fixture"]


def sample(target, seconds, sound):
    cmd = ["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=160x96:rate=5"]
    if sound:
        cmd += ["-f", "lavfi", "-i", "sine=frequency=600:sample_rate=16000", "-c:a", "aac"]
    subprocess.run(cmd + ["-threads", "1", "-c:v", "mpeg4", "-t", str(seconds),
                          "-movflags", "+faststart", str(target)], timeout=25, check=True)


def fake_speech(f):
    # Stub only the final model runner in this disposable process PATH. The actual
    # decoder, PCM conversion, installed-pack gates, I/O and time slicing all run.
    folder = f.root / "data/speech-v1/whisper"
    (folder / "model").mkdir(parents=True)
    (folder / "owner").write_bytes(b"VectoCode local speech v1\n")
    lock = Path(__file__).resolve().parents[1] / "crates/vectocode-core/src/voice/speech.lock.json"
    (folder / "verified").write_bytes(hashlib.sha256(lock.read_bytes()).digest())
    for item in ["model/tiny-decoder.int8.onnx", "core.whl", "binding.whl"]:
        (folder / item).touch()
    engine["install_py_shim"](f.bin, "python3", "#!" + sys.executable + "\n" + '''
import io,json,sys,wave
header = json.loads(sys.stdin.buffer.readline())
assert header["action"]=="transcribe" and header["pack"]=="whisper"
audio = wave.open(io.BytesIO(sys.stdin.buffer.read()))
assert audio.getnchannels()==1 and audio.getframerate()==16000 and audio.getsampwidth()==2
assert 0 < audio.getnframes() <= 240000
assert any(audio.readframes(audio.getnframes()))
print("synthetic speech response")
''')


def run(f):
    for tool in ("ffmpeg", "ffprobe"):
        engine["link_tool"](f.bin, tool, shutil.which(tool))
    video = f.repo / "sample.mp4"
    sample(video, 67, True)
    sample(f.repo / "silent.mp4", 2, False)
    (f.repo / "broken.mp4").write_bytes(b"invalid")
    engine["link_dir"](f.repo / "external", f.root)
    has_file_symlink = False
    try:
        (f.repo / "alias.mp4").symlink_to(video)
        has_file_symlink = True
    except OSError:
        has_file_symlink = False
    f.start()
    pid = f.api("projects", {"name":"Local media","path":str(f.repo)})["project"]["id"]
    request = dict(projectId=pid, worktree="main", path="sample.mp4")
    def window(status=200, **kw):
        return f.api("media/extract", {**request,**kw},status)
    invalid_paths = ["../sample.mp4","/etc/video.mp4","external/repo/sample.mp4",".env"]
    if has_file_symlink:
        invalid_paths.append("alias.mp4")
    for invalid in invalid_paths:
        window(403,path=invalid)
        f.api("media/inspect",dict(request,path=invalid),403)
    linked_stream_path = "alias.mp4" if has_file_symlink else "external/repo/sample.mp4"
    try:
        urlopen(f.base+"/api/media/stream?project_id="+pid+"&path="+linked_stream_path,timeout=5)
        raise AssertionError("Linked media stream was opened")
    except HTTPError as err:
        assert err.code==403
    window(400,path="broken.mp4")
    for values in [dict(startSec=67),dict(startSec=-1),dict(maxFrames=13),dict(windowSec=91)]:
        window(400,**values)
    print("PASS    Isolated paths, linked stream, corrupt input, window and seek limits")
    silent = window(path="silent.mp4",maxFrames=2)
    assert silent["transcriptStatus"]=="no_audio" and silent["nextStartSec"] is None, silent.keys()
    unavailable = window(maxFrames=1)
    assert unavailable["transcriptStatus"]=="unavailable" and unavailable["warnings"]
    assert window(maxFrames=1,transcribe=False)["transcriptStatus"]=="disabled"
    fake_speech(f)
    with wave.open(str(f.repo / "quiet.wav"), "wb") as quiet:
        quiet.setparams((1,2,16000,0,"NONE","not compressed"))
        quiet.writeframes(bytes(32000*3))
    muted=window(path="quiet.wav",startSec=1.25)
    assert muted["transcriptStatus"]=="silent" and muted["endSec"]==3
    assert not muted["transcriptSegments"] and not muted["keyframes"]
    token=unavailable["sourceVersion"]
    pos, frames, chunks = 0, [], []
    while pos is not None:
        batch = window(sourceVersion=token,startSec=pos)
        assert batch["transcriptStatus"]=="ready" and not batch["warnings"],batch["warnings"]
        assert batch["startSec"]==pos and batch["endSec"]>pos
        for image in batch["keyframes"]:
            assert pos<=image["timestampSec"]<batch["endSec"] and image["path"] is None
            prefix, data = image["dataUrl"].split(",",1)
            jpeg = base64.b64decode(data,validate=True)
            assert prefix=="data:image/jpeg;base64" and jpeg[:3]==b"\xff\xd8\xff" and jpeg[-2:]==b"\xff\xd9"
            frames.append(jpeg)
        for segment in batch["transcriptSegments"]:
            assert segment["text"]=="synthetic speech response"
            chunks.append((segment["startSec"],segment["endSec"]))
        pos=batch["nextStartSec"]
        assert len(frames)<=18
    assert len(frames)==18 and len(set(frames))>12 and chunks==[(0,15),(15,30),(30,45),(45,60),(60,67)], chunks
    print("PASS    Real JPEGs beyond twelve frames, end-of-file, silent track, offline pack failure and 5 timestamped 16 kHz synthetic recognizer clips")
    size=(1<<31)+37
    with video.open("r+b") as out:
        out.truncate(size)  # Sparse tail, no full-file allocation.
    window(409,sourceVersion=token)
    meta=f.api("media/inspect",request)
    assert meta["sizeBytes"]==size
    with urlopen(Request(f.base+meta["streamUrl"],headers={"Range":f"bytes={size-4}-{size-1}"}),timeout=4) as r:
        assert r.status==206 and r.read()==b"\0"*4
    large=window(maxFrames=1,startSec=60,transcribe=False)
    assert large["sizeBytes"]==size and large["keyframes"][0]["timestampSec"]==60
    engine["remove_tool"](f.bin, "ffmpeg")
    assert "ffmpeg" in json.dumps(window(400,maxFrames=1))
    assert not f.calls("claude") and not f.calls("codex")
    print("PASS    Source invalidation, seek and extraction from a >2 GiB sparse file, missing decoder, zero provider calls")


if __name__=="__main__":
    if len(sys.argv)!=2:
        raise SystemExit("Pass the built vectocode-server binary as the only argument.")
    with TemporaryDirectory(prefix="vc-media-") as tmp:
        fixture=Fixture(Path(tmp),Path(sys.argv[1]).resolve())
        try:
            run(fixture)
        finally:
            fixture.stop()
