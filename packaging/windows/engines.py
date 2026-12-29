"""Build-time only. Stage verified Windows engines beside the application before NSIS packaging."""
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import zipfile

PACKAGES = json.loads(Path(__file__).with_name("packages.json").read_text("utf-8"))
EXTRAS = {
    "zstd.zip": (
        "https://github.com/meta/zstd/releases/download/v1.6.0/zstd-v1.6.0-win64.zip",
        "d1b4337932739f4dca65c9e98517d1dc6724d6f378dfff2ebb0ead81b9e6d4f2",
    ),
    "calibre.msi": (
        "https://github.com/kovidgoyal/calibre/releases/download/v9.21.0/calibre-64bit-9.21.0.msi",
        "7cf0b104dc427adebd89284b6d3324da687be29a14a956ec734c14557d9d682c",
    ),
    "ggml-tiny.bin": (
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin",
        "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
    ),
}
EXECUTABLES = {"antiword", "magick", "rsvg-convert", "dcraw_emu", "pdftocairo",
               "tesseract", "espeak-ng", "whisper-cli", "ffmpeg", "ffprobe"}


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def fetch(cache, name):
    path = cache / name
    if name in EXTRAS:
        url, expected = EXTRAS[name]
        sources = [url]
    else:
        expected = PACKAGES[name]
        sources = ["https://" + host + "/mingw/ucrt64/" + name
                   for host in ("repo.msys2.org", "mirror.msys2.org")]
    if path.is_file() and digest(path) == expected:
        return path
    for attempt in range(4):
        try:
            url = sources[attempt % len(sources)]
            request = urllib.request.Request(url, headers={"User-Agent": "DocuPilot-Windows-Build/1"})
            with urllib.request.urlopen(request, timeout=90) as src, path.open("wb") as dst:
                if not src.url.startswith("https://"):
                    raise ValueError("HTTPS required")
                while chunk := src.read(1024 * 1024):
                    dst.write(chunk)
                    if dst.tell() > 400_000_000:
                        raise ValueError("Download exceeds limit")
            if digest(path) != expected:
                raise OSError("SHA256 mismatch")
            return path
        except OSError:
            if attempt == 3:
                raise
            time.sleep(2 ** attempt)


def extract_package(path, dest, zstd):
    # Read only regular runtime files, never package scripts, links or build files.
    with subprocess.Popen([zstd, "-dcq", path], stdout=subprocess.PIPE,
                          creationflags=subprocess.CREATE_NO_WINDOW) as proc:
        with tarfile.open(fileobj=proc.stdout, mode="r|") as package:
            for entry in package:
                if not entry.isfile() or not entry.name.startswith("ucrt64/"):
                    continue
                rel = entry.name.removeprefix("ucrt64/")
                if ":" in rel or "\\" in rel or ".." in rel.split("/"):
                    raise ValueError("Invalid archive path")
                dst = dest / rel
                if rel.startswith("bin/"):
                    if dst.suffix.lower() != ".dll" and dst.name not in {n + ".exe" for n in EXECUTABLES}:
                        continue
                elif not rel.startswith(("etc/", "lib/ImageMagick-", "lib/libheif/",
                                         "share/antiword/", "share/tessdata/", "share/espeak-ng-data/",
                                         "share/poppler/", "share/licenses/", "share/ImageMagick-")):
                    continue
                # ImageMagick loads its HEIC and PNG modules through libltdl's .la files.
                if rel.endswith(".a"):
                    continue
                # Keep Whisper on a portable CPU backend, even on hosts without GPU drivers.
                if dst.name.startswith("ggml-") and dst.name not in {
                    "ggml-1.dll", "ggml-base-1.dll", "ggml-cpu-x64.dll"
                }:
                    continue
                dst.parent.mkdir(parents=True, exist_ok=True)
                with package.extractfile(entry) as source, dst.open("wb") as output:
                    shutil.copyfileobj(source, output)
        proc.stdout.read()
        if proc.wait():
            raise RuntimeError(f"Decompression failed for {path.name}")


def complete(root):
    required = ["calibre/ebook-convert.exe", "share/ggml-tiny.bin", "bin/ggml-cpu-x64.dll",
                "share/tessdata/eng.traineddata", "share/tessdata/spa.traineddata"]
    required.extend(f"bin/{name}.exe" for name in EXECUTABLES)
    return (all((root / path).is_file() for path in required)
            and all(any(root.glob(f"lib/ImageMagick-*/modules-*/coders/{codec}.{ext}"))
                    for codec in ("heic", "png") for ext in ("la", "dll")))


def stage():
    here = Path(__file__).resolve().parent
    root = here.parents[1]
    cache = root / ".local-tools/windows-build"
    target = root / "src-tauri/binaries/engines"
    sources = json.loads((here / "sources.json").read_text("utf-8"))
    if sources.keys() != PACKAGES.keys():
        raise ValueError("Incomplete Windows source manifest")
    cache.mkdir(exist_ok=True, parents=True)
    target.parent.mkdir(exist_ok=True, parents=True)
    files = list(EXTRAS) + list(PACKAGES)
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        futures = {pool.submit(fetch, cache, n): n for n in files}
        for index, result in enumerate(concurrent.futures.as_completed(futures), 1):
            name = futures[result]
            try:
                result.result()
            except Exception:
                print("Failed:", name, flush=True)
                raise
            print(f"{index}/{len(files)} {name}", flush=True)
    with tempfile.TemporaryDirectory(dir=cache) as folder:
        work = Path(folder)
        tools = work / "runtime"
        zstd = work / "zstd.exe"
        with zipfile.ZipFile(cache / "zstd.zip") as package:
            zstd.write_bytes(package.read("zstd-v1.6.0-win64/zstd.exe"))
        print("Extracting tools...", flush=True)
        for name in PACKAGES:
            extract_package(cache / name, tools, zstd)
        shutil.copyfile(cache / "ggml-tiny.bin", tools / "share/ggml-tiny.bin")
        print("Extracting Calibre...", flush=True)
        calibre = work / "calibre"
        subprocess.run([str(Path(os.environ["SystemRoot"]) / "System32/msiexec.exe"),
                        "/a", cache / "calibre.msi", "/qn", "/norestart",
                        "TARGETDIR=" + str(calibre)], check=True, timeout=300,
                       creationflags=subprocess.CREATE_NO_WINDOW)
        converter = next(calibre.rglob("ebook-convert.exe"))
        shutil.move(converter.parent, tools / "calibre")
        if not complete(tools):
            raise RuntimeError("Missing engine files")
        notices = tools / "notices"
        shutil.copytree(here / "licenses", notices)
        for filename in ("packages.json", "sources.json", "README.md"):
            shutil.copyfile(here / filename, notices / filename)
        (tools / "ready").write_text("1", encoding="ascii")
        # The installer test verifies every file against this build-time inventory.
        files = {p.relative_to(tools).as_posix(): digest(p)
                 for p in sorted(tools.rglob("*")) if p.is_file()}
        if target.exists():
            if not (target / "ready").is_file():
                raise RuntimeError("Refusing to replace unrecognized folder")
            target.rename(work / "previous")
        tools.rename(target)
        (cache / "staged.json").write_text(json.dumps(files), encoding="utf-8")
        print(f"Staged {len(files)} files for offline installation", flush=True)


if __name__ == "__main__":
    if sys.argv[1:] != ["--stage"] or os.name != "nt":
        sys.exit("Run engines.py --stage on a Windows build machine.")
    stage()
