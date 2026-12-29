"""Version 2 operations. All arguments to external tools are closed and local."""

import base64
import csv
import html
import json
import re
import zipfile
from pathlib import Path

from docupilot_worker.documents import (
    ET,
    PICTURES,
    Image,
    archive,
    compare,
    convert_text,
    external,
    extract,
    pdf,
    picture,
    summarize,
    write_pdf,
)
from docupilot_worker.form_editor import forms
from docupilot_worker.pdf_tools import edit_pdf


def media(path, out, quality):
    codec = {
        ".wav": ["-c:a", "pcm_s16le"],
        ".mp3": ["-c:a", "libmp3lame", "-b:a", "192k"],
        ".flac": ["-c:a", "flac"],
        ".m4a": ["-c:a", "aac", "-b:a", "192k"],
        ".avi": ["-c:v", "mpeg4", "-q:v", "4", "-c:a", "libmp3lame"],
        ".mp4": [
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-crf",
            str(36 - quality // 5),
            "-c:a",
            "aac",
        ],
    }[out.suffix]
    video = out.suffix in (".avi", ".mp4")
    streams = ["-map", "0:v:0", "-map", "0:a:0?"] if video else ["-map", "0:a:0"]
    fmt = {
        "mp3": "mp3",
        "wav": "wav",
        "flac": "flac",
        "ogg": "ogg",
        "aiff": "aiff",
        "m4a": "mov",
        "avi": "avi",
        "mp4": "mov",
        "mov": "mov",
        "mkv": "matroska",
        "webm": "matroska",
        "gif": "gif",
    }[path.suffix[1:]]
    external(
        "ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-f",
        fmt,
        "-i",
        path,
        *streams,
        "-map_metadata",
        "-1",
        *codec,
        "-threads",
        "3",
        out,
    )
    check = json.loads(
        external(
            "ffprobe",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-show_streams",
            "-of",
            "json",
            out,
        )
    )
    if not any(
        s["codec_type"] == ("video" if video else "audio") for s in check["streams"]
    ):
        raise ValueError("INVALID")


def save_images(images, out, quality):
    if out.suffix == ".pdf":
        pages = [im.convert("RGB") for im in images]
        pages[0].save(out, save_all=True, append_images=pages[1:], quality=quality)
        return
    for i, im in enumerate(images, 1):
        dest = out if len(images) == 1 else Path(f"page-{i:04d}{out.suffix}")
        if out.suffix == ".jpg":
            fg = im.convert("RGBA")
            im = Image.new("RGB", fg.size, "white")
            im.paste(fg, mask=fg.getchannel("A"))
        im.save(dest, quality=quality)
        with Image.open(dest) as check:
            check.verify()
    if len(images) > 1:
        pack_pages(out)


def pack_pages(out):
    with zipfile.ZipFile("result.zip", "x") as z:
        for p in sorted(Path.cwd().glob(f"page-*{out.suffix}")):
            z.write(p, p.name)
    return "zip"


def convert_image(path, out, quality):
    ext = path.suffix[1:]
    if ext == "pdf":
        count = len(pdf(path).pages)
        for i in range(1, count + 1):
            name = f"page-{i:04d}" if count > 1 else "result"
            args = ["-f", str(i), "-l", str(i), "-r", "144"]
            if out.suffix == ".svg":
                external("pdftocairo", "-svg", *args, path, name + ".svg")
                ET.parse(name + ".svg")
            else:
                flags = (
                    ["-jpeg", "-jpegopt", f"quality={quality}"]
                    if out.suffix == ".jpg"
                    else ["-png"]
                )
                external("pdftocairo", *flags, "-singlefile", *args, path, name)
                picture(Path(name + out.suffix))
        if count > 1:
            pack_pages(out)
    elif ext == "gif":
        with Image.open(path, formats=["GIF"]) as gif:
            gif.save(out, save_all=True, quality=quality, loop=gif.info.get("loop", 1))
    elif ext == "tiff":
        with Image.open(path, formats=["TIFF"]) as src:
            pages = []
            for i in range(src.n_frames):
                src.seek(i)
                pages.append(src.copy())
            save_images(pages, out, quality)
    else:
        if ext == "svg":
            raw = path.read_bytes()
            root = ET.fromstring(raw)
            if not root.tag.endswith("svg") or re.search(
                rb"(?i)href\s*=|url\s*\(|@import|<script", raw
            ):
                raise ValueError("INVALID")
            external("rsvg-convert", "-o", "decoded.png", data=raw)
            path = Path("decoded.png")
        elif ext == "raw":
            external("dcraw_emu", "-a", "-T", "-Z", "decoded.tiff", path)
            path = Path("decoded.tiff")
        save_images([picture(path)], out, quality)


def report(paths, opt, out):
    result = compare(paths, opt)
    if not out:
        return result
    rows = result["rows"]
    if out.suffix == ".html":
        content = '<!doctype html><meta charset="utf-8"><title>DocuPilot</title><h1>DocuPilot</h1>'
        content += "<pre>" + html.escape("\n".join(opt["hashes"])) + "</pre>"
        content += "".join(
            f'<img width="480" src="data:image/png;base64,{img}">'
            for img in result.get("images", [])
        )
        content += (
            "<table>"
            + "".join(
                "<tr>"
                + "".join(
                    "<td><pre>"
                    + html.escape(str(v if v is not None else ""))
                    + "</pre></td>"
                    for v in r
                )
                + "</tr>"
                for r in rows
            )
            + "</table>"
        )
        out.write_text(content, "utf8")
    elif out.suffix == ".csv":
        with out.open("x", newline="", encoding="utf8") as file:
            writer = csv.writer(file)
            writer.writerow(["#A", "A", "#B", "B"])
            for row in rows:
                writer.writerow(
                    [
                        "'" + v
                        if isinstance(v, str)
                        and v.lstrip().startswith(("=", "@", "+", "-"))
                        else v
                        for v in row
                    ]
                )
    else:
        write_pdf(
            "\n".join(opt["hashes"] + [f"- {a} {b}\n+ {c} {d}" for a, b, c, d in rows]),
            out,
        )
    return {}


def run(task):
    op, ext, opt = task["op"], task["output"], task["options"]
    if not re.fullmatch(r"[a-z0-9-]+", op) or not re.fullmatch(r"[a-z0-9]*", ext):
        raise ValueError("INVALID")
    paths = []
    for i, suffix in enumerate(task["inputs"]):
        if not re.fullmatch(r"[a-z0-9]{1,8}", suffix):
            raise ValueError("INVALID")
        path = Path(f"in{i}.{suffix}")
        if path.is_symlink() or not path.is_file():
            raise ValueError("INVALID")
        paths.append(path)
    if not paths:
        raise ValueError("INVALID")
    first = paths[0]
    out = Path("result." + ext) if ext else None
    if out and (out.exists() or out.is_symlink()):
        raise ValueError("INVALID")
    quality = opt["quality"]
    result = {}
    if op == "read":
        pages, scanned = extract(first, opt["lang"])
        result = dict(
            pages=pages, scanned=scanned, summary=summarize(pages, opt["length"])
        )
    elif op in ("fields", "fill"):
        result = forms(first, out, opt)
    elif op in ("compare", "report-html", "report-pdf", "report-csv"):
        result = report(paths, opt, out)
    elif op == "export-pdf":
        write_pdf(opt["text"], out)
    elif op in ("export-txt", "export-md"):
        out.write_text(opt["text"], "utf8")
    elif op in ("merge", "extract", "rotate", "split", "images-pdf"):
        edit_pdf(op, paths, out, opt)
    elif op in ("text-to-audio", "speak", "export-wav", "export-mp3"):
        voice = "es" if opt["lang"].startswith("spa") else "en"
        content = first.read_bytes() if op == "text-to-audio" else opt["text"].encode()
        if op == "speak":
            content = content[:1500].decode("utf8", "ignore").encode()
        if not content.strip() or len(content) > 250000:
            raise ValueError("LIMIT")
        external(
            "espeak-ng",
            "--stdin",
            "-v",
            voice,
            "-s",
            str(opt.get("speed", 160)),
            "-w",
            "voice.wav",
            data=content,
        )
        if op == "speak":
            result = {
                "audio": base64.b64encode(Path("voice.wav").read_bytes()).decode()
            }
        elif ext == "mp3":
            media(Path("voice.wav"), out, quality)
        else:
            Path("voice.wav").rename(out)
    elif op == "audio-to-text":
        model = Path(task["model"])
        if (
            not model.is_absolute()
            or model.suffix.lower() != ".bin"
            or not model.is_file()
        ):
            raise ValueError("DEPENDENCY")
        fmt = {
            "mp3": "mp3",
            "wav": "wav",
            "flac": "flac",
            "ogg": "ogg",
            "aiff": "aiff",
            "m4a": "mov",
        }[first.suffix[1:]]
        language = {"spa": "es", "eng": "en", "spa+eng": "auto"}[opt["lang"]]
        flag = {"txt": "-otxt", "srt": "-osrt", "vtt": "-ovtt"}[ext]
        external(
            "ffmpeg",
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-f",
            fmt,
            "-i",
            first,
            "-map",
            "0:a:0",
            "-ar",
            "16000",
            "-ac",
            "1",
            "-c:a",
            "pcm_s16le",
            "speech.wav",
        )
        external(
            "whisper-cli",
            "-ng",
            "-t",
            "3",
            "-m",
            model,
            "-l",
            language,
            "-f",
            "speech.wav",
            "-of",
            "result",
            flag,
        )
        if not out.read_text(encoding="utf8").removeprefix("WEBVTT").strip():
            raise ValueError("INVALID")
    elif op == "epub-to-mobi":
        # Only pass a newly written, resource-free book to Calibre.
        convert_text(first, Path("safe.epub"), opt["lang"])
        external("ebook-convert", "safe.epub", out)
        if out.read_bytes()[60:68] != b"BOOKMOBI":
            raise ValueError("INVALID")
    elif ext in ("mp4", "avi", "wav", "mp3", "m4a", "flac"):
        media(first, out, quality)
    elif ext in ("jpg", "png", "svg", "webp") or op == "tiff-to-pdf":
        convert_image(first, out, quality)
    else:
        convert_text(first, out, opt["lang"])
    if out:
        if Path("result.zip").is_file():
            ext = "zip"
            out = Path("result.zip")
        if not out.stat().st_size or out.is_symlink():
            raise ValueError("INVALID")
        if ext == "pdf":
            pdf(out)
        elif ext in ("docx", "epub", "odt", "zip"):
            with archive(out) as z:
                if z.testzip() or not z.namelist():
                    raise ValueError("INVALID")
        elif ext in PICTURES:
            picture(out)
    return {"output": ext, **result}


def main(payload):
    try:
        if payload["protocolVersion"] != 2 or not re.fullmatch(
            "[0-9a-f]{64}", payload["nonce"]
        ):
            raise ValueError("INVALID")
        result = run(payload)
        encoded = json.dumps(result, ensure_ascii=False).encode()
        if len(encoded) > 12_000_000:
            raise ValueError("LIMIT")
        with open("data.json", "xb") as stream:
            stream.write(encoded)
        return {"nonce": payload["nonce"], "code": "OK"}
    except Exception as exc:
        allowed = {
            "REQUIRED",
            "INVALID",
            "LIMIT",
            "KEY",
            "DIMENSIONS",
            "OCR",
            "RANGE",
            "PDF_LOCKED",
            "DEPENDENCY",
        }
        code = (
            str(exc)
            if isinstance(exc, ValueError) and str(exc) in allowed
            else "INVALID"
        )
        return {"nonce": payload.get("nonce"), "code": code}
