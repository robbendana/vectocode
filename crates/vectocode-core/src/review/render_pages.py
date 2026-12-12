"""Noninteractive page renderer. Launched only in pages.rs's disposable sandbox."""
from io import BytesIO
import os
from pathlib import Path
import re
import resource
import shutil
import struct
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile

MIB = 1024 * 1024
TOOLS, INVALID, ACTIVE, LIMIT, TIME, OFFICE, RANGE = range(71, 78)


def require(condition, error=INVALID):
    if not condition:
        raise SystemExit(error)


def run(*args, output=None):
    with open(output or os.devnull, "wb") as out:
        result = subprocess.run(args, timeout=35, stdin=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL, stdout=out)
    require(result.returncode == 0)


def check_package(source, ext):
    # Reject active, encrypted and unusually large packages before running any
    # importer. Do not extract user-controlled paths into the filesystem.
    with zipfile.ZipFile(source) as archive:
        files = archive.infolist()
        require(len(files) <= 2500 and sum(f.file_size for f in files) <= 96 * MIB, LIMIT)
        names = set()
        for item in files:
            name = item.filename.lower()
            require(name not in names and not name.startswith(("/", "\\"))
                    and ".." not in name.split("/") and "\\" not in name)
            names.add(name)
            require(not item.flag_bits & 1 and item.compress_type in (0, 8))
            if re.fullmatch(r"(?:word|ppt)/printersettings/printersettings[0-9]+\.bin", name):
                continue
            require(not re.search(r"(?:^|/)(?:basic|scripts|activex|embeddings|externallinks)/"
                                  r"|vbaproject|\.bin$|\.exe$|\.dll$|\.js$", name), ACTIVE)
            if not name.endswith((".xml", ".rels", ".svg")):
                continue
            require(item.file_size <= 16 * MIB, LIMIT)
            raw = archive.read(item)
            require(not re.search(br"\x00|<!doctype|<!entity|macroenabled|vnd\.sun\.star\.script"
                                  br"|ddeauto|dde-link|vbaproject|<script\b", raw, re.I), ACTIVE)
            for _, node in ET.iterparse(BytesIO(raw), events=("end",)):
                tag = node.tag.rsplit("}", 1)[-1].lower()
                require(tag not in {"script", "event-listener", "oleobject", "encryption-data",
                                    "altchunk", "object-ole", "externaldata"}, ACTIVE)
                if tag == "relationship":
                    target = node.get("Target", "").strip()
                    if (node.get("TargetMode", "").lower() == "external"
                            or re.match(r"^(?:\w+:|[/\\]{2})", target)):
                        # Ordinary clickable links are inert in raster output.
                        require(node.get("Type", "").endswith("/hyperlink")
                                and target.lower().startswith(("http:", "https:", "mailto:")), ACTIVE)
                for key, val in node.attrib.items():
                    if key.rsplit("}", 1)[-1].lower() in {"href", "src"} and tag != "a":
                        require(not re.match(r"^(?:\w+:|[/\\]|\.\.)", val.strip()), ACTIVE)
                node.clear()
        if ext in ("odt", "odp"):
            kind = b"text" if ext == "odt" else b"presentation"
            require("content.xml" in names and archive.read("mimetype")
                    == b"application/vnd.oasis.opendocument." + kind)
        else:
            main = "word/document.xml" if ext == "docx" else "ppt/presentation.xml"
            require(main in names and "[content_types].xml" in names)


def convert_office(source, ext):
    check_package(source, ext)
    require(shutil.which("soffice"), OFFICE)
    profile = Path("profile/user")
    profile.mkdir(parents=True)
    (profile / "registrymodifications.xcu").write_text(
        '<oor:items xmlns:oor="http://openoffice.org/2001/registry">'
        '<item oor:path="/org.openoffice.Office.Common/Security/Scripting">'
        '<prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop>'
        '<prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop>'
        '</item></oor:items>', encoding="utf-8")
    run("soffice", "-env:UserInstallation=" + profile.parent.absolute().as_uri(),
        "--headless", "--norestore", "--nologo", "--nodefault", "--nofirststartwizard",
        "--convert-to", "pdf", "--outdir", ".", str(source))


def main(ext, first, limit):
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    for kind, cap in [(resource.RLIMIT_CPU, 35), (resource.RLIMIT_FSIZE, 48 * MIB),
                      (resource.RLIMIT_AS, 2048 * MIB), (resource.RLIMIT_NOFILE, 256)]:
        ceiling = resource.getrlimit(kind)[1]
        cap = cap if ceiling == resource.RLIM_INFINITY else min(ceiling, cap)
        resource.setrlimit(kind, (cap, cap))
    require(all(shutil.which(tool) for tool in ("pdfinfo", "pdftoppm", "pdftotext")), TOOLS)
    source = Path("input." + ext)
    source.write_bytes(sys.stdin.buffer.read(24 * MIB + 1))
    require(0 < source.stat().st_size <= 24 * MIB, LIMIT)
    if ext != "pdf":
        convert_office(source, ext)
    pdf = "input.pdf"
    require(Path(pdf).is_file())
    run("pdfinfo", pdf, output="info")
    info = Path("info").read_bytes()
    pages = re.findall(rb"^Pages:\s+(\d+)\s*$", info, re.M)
    require(len(pages) == 1 and not re.search(rb"^Encrypted:\s+yes", info, re.M))
    total = int(pages[0])
    require(0 < total <= 0x7fffffff)
    require(1 <= first <= total and 1 <= limit <= 12, RANGE)
    last = min(first + limit - 1, total)
    window = ("-f", str(first), "-l", str(last))
    run("pdftotext", "-enc", "UTF-8", "-layout", *window, pdf, "text")
    text = Path("text").read_bytes().split(b"\x0c")
    run("pdftoppm", "-png", "-scale-to", "1600", *window, pdf, "page")
    images = sorted(Path(".").glob("page-*.png"), key=lambda f: int(f.stem.split("-")[1]))
    require([int(f.stem.split("-")[1]) for f in images] == list(range(first, last + 1)))
    require(sum(p.stat().st_size for p in images) <= 30 * MIB, LIMIT)
    out = sys.stdout.buffer
    out.write(struct.pack(">III", total, first, len(images)))
    for index, image in enumerate(images):
        words = text[index].strip() if index < len(text) else b""
        words = words[:32768].decode("utf-8", errors="ignore").encode()
        out.write(struct.pack(">II", image.stat().st_size, len(words)))
        out.write(image.read_bytes())
        out.write(words)


if __name__ == "__main__":
    try:
        main(sys.argv[1], int(sys.argv[2]), int(sys.argv[3]))
    except subprocess.TimeoutExpired:
        sys.exit(TIME)
    except Exception:
        sys.exit(INVALID)
