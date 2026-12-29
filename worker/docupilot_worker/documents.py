"""Document operations on private copies. No external links are followed."""

import base64
import csv
import difflib
import html
import io
import json
import os
import re
import subprocess
import sys
import textwrap
import warnings
import zipfile
from collections import Counter
from pathlib import Path

import mistune
from defusedxml import ElementTree as ET
from docx import Document
from PIL import Image, ImageChops, ImageOps
from pypdf import PdfReader
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen import canvas
from striprtf.striprtf import rtf_to_text

MAX_PDF_PAGES = 300
MAX_ARCHIVE_BYTES = 64_000_000
Image.MAX_IMAGE_PIXELS = 32_000_000
warnings.simplefilter("error", Image.DecompressionBombWarning)
PICTURES = {"jpg", "png", "bmp", "tiff", "webp", "gif", "heic"}
TOOLS = {
    "whisper-cli",
    "pdftocairo",
    "tesseract",
    "ffmpeg",
    "ffprobe",
    "magick",
    "rsvg-convert",
    "espeak-ng",
    "antiword",
    "ebook-convert",
    "dcraw_emu",
}


def windows_tool(root, tool):
    if tool not in TOOLS or not root.is_absolute():
        raise ValueError("DEPENDENCY")
    if tool == "ebook-convert":
        return root / "calibre/ebook-convert.exe"
    return root / "bin" / (tool + ".exe")


def binary(tool):
    if tool not in TOOLS:
        raise ValueError("DEPENDENCY")
    if os.name == "nt":
        prefix = os.environ.get("DOCUPILOT_TOOLS")
        if not prefix:
            # An absent installation must not trigger a search in the current folder.
            return Path(os.environ["SystemRoot"]) / "System32/DocuPilot-absent" / (tool + ".exe")
        return windows_tool(Path(prefix), tool)
    system = Path("/usr/bin", tool)
    prefix = os.environ.get("DOCUPILOT_TOOLS", "")
    if system.is_file() or not prefix or not Path(prefix).is_absolute():
        return system
    return Path(prefix, "bin", tool)


def external(tool, *args, data=None):
    exe = binary(tool)
    if not exe.is_file():
        raise ValueError("DEPENDENCY")
    env = {
        "PATH": "/usr/bin",
        "HOME": str(Path.cwd()),
        "TMPDIR": str(Path.cwd()),
        "LANG": "C.UTF-8",
        "OMP_THREAD_LIMIT": "2",
        "MAGICK_THREAD_LIMIT": "2",
    }
    if os.name == "nt":
        root = exe.parent.parent
        system = Path(os.environ["SystemRoot"])
        temp = str(Path.cwd())
        # The PyInstaller DLL directory belongs to Python, not to external engines.
        if getattr(sys, "frozen", False):
            import ctypes
            ctypes.windll.kernel32.SetDllDirectoryW(None)
        env.update(
            SystemRoot=str(system), WINDIR=str(system),
            PATH=os.pathsep.join(map(str, [exe.parent, system / "System32", system])),
            TEMP=temp, TMP=temp, USERPROFILE=temp, LOCALAPPDATA=temp, APPDATA=temp,
            CALIBRE_CONFIG_DIRECTORY=str(Path.cwd() / "calibre-config"),
            CALIBRE_TEMP_DIR=temp, QT_QPA_PLATFORM="offscreen",
            TESSDATA_PREFIX=str(root / "share/tessdata"),
            ESPEAK_DATA_PATH=str(root / "share/espeak-ng-data"),
            ANTIWORDHOME=str(root / "share/antiword"),
            MAGICK_HOME=str(root), MAGICK_CONFIGURE_PATH=str(root / "etc/ImageMagick-7"),
            OPENBLAS_NUM_THREADS="1", OMP_NUM_THREADS="2",
        )
        if tool == "magick":
            coders = next(root.glob("lib/ImageMagick-*/modules-*/coders"), None)
            if coders:
                env["MAGICK_CODER_MODULE_PATH"] = str(coders)
        if tool == "whisper-cli":
            env["GGML_BACKEND_PATH"] = str(root / "bin/ggml-cpu-x64.dll")
    elif exe.parent != Path("/usr/bin"):
        prefix = exe.parent.parent
        if tool == "whisper-cli":
            env["GGML_BACKEND_PATH"] = str(prefix / "lib/ggml/libggml-cpu-x64.so")
        env.update(
            LD_LIBRARY_PATH=str(prefix / "lib"),
            TESSDATA_PREFIX=str(prefix / "share/tessdata"),
            ESPEAK_DATA_PATH=str(prefix / "share/espeak-ng-data"),
            ANTIWORDHOME=str(prefix / "share/antiword"),
        )
    return subprocess.run(
        [str(exe), *args],
        env=env,
        input=data or b"",
        timeout=110,
        creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        check=True,
    ).stdout


def pdf(path):
    reader = PdfReader(path)
    if reader.is_encrypted:
        raise ValueError("PDF_LOCKED")
    if len(reader.pages) > MAX_PDF_PAGES:
        raise ValueError("LIMIT")
    if not len(reader.pages):
        raise ValueError("INVALID")
    return reader


def archive(path):
    z = zipfile.ZipFile(path)
    if (
        len(z.filelist) > 3000
        or sum(i.file_size for i in z.filelist) > MAX_ARCHIVE_BYTES
        or any(i.file_size > 1000 * max(1, i.compress_size) for i in z.filelist)
    ):
        raise ValueError("LIMIT")
    return z


def plain_html(raw):
    raw = re.sub(r"(?is)<(script|style)\b[^>]*>.*?</\1\s*>", "", raw)
    raw = re.sub(r"(?i)</?(?:p|br|div|h[1-6]|li|tr)\b[^>]*>", "\n", raw)
    return html.unescape(re.sub(r"<[^>]*>", "", raw)).strip()


def picture(path):
    ext = path.suffix[1:]
    if ext == "heic":
        external("magick", "HEIC:" + str(path) + "[0]", "decoded.png")
        return picture(Path("decoded.png"))
    image = Image.open(path, formats=[{"jpg": "JPEG"}.get(ext, ext.upper())])
    image.load()
    return ImageOps.exif_transpose(image)


def ocr(path, lang):
    return external("tesseract", path, "stdout", "-l", lang).decode().strip()


def extract(path, lang="eng"):
    ext = path.suffix[1:]
    if ext == "pdf":
        pages, scanned = [], []
        for n, page in enumerate(pdf(path).pages, 1):
            text = page.extract_text().strip()
            if not text:
                scanned.append(n)
                if (
                    binary("tesseract").exists()
                    and binary("pdftocairo").exists()
                ):
                    external(
                        "pdftocairo",
                        "-png",
                        "-f",
                        str(n),
                        "-l",
                        str(n),
                        "-singlefile",
                        "-scale-to",
                        "2300",
                        path,
                        "scan",
                    )
                    text = ocr("scan.png", lang)
            pages.append(text)
        if not any(pages):
            raise ValueError("OCR")
        return pages, scanned
    if ext in PICTURES:
        picture(path).save("scan.png")
        text = ocr("scan.png", lang)
        if not text:
            raise ValueError("OCR")
        return [text], [1]
    if ext in ("docx", "odt", "epub"):
        with archive(path) as z:
            if ext == "epub":
                texts = [
                    plain_html(z.read(n).decode())
                    for n in z.namelist()
                    if n.endswith((".html", ".xhtml"))
                ]
                if not texts:
                    raise ValueError("INVALID")
                return texts, []
            names = (
                ["content.xml"]
                if ext == "odt"
                else ["word/document.xml"]
                + [
                    n
                    for n in z.namelist()
                    if re.fullmatch(r"word/(header|footer)\d+.xml", n)
                ]
            )
            paragraphs = []
            for name in names:
                root = ET.fromstring(z.read(name))
                for node in root.iter():
                    if node.tag.endswith(("}p", "}h")):
                        paragraphs.append("".join(node.itertext()))
            return ["\n".join(paragraphs)], []
    if ext == "doc":
        return [external("antiword", "-m", "UTF-8.txt", path).decode()], []
    text = path.read_text("utf-8-sig")
    if "\0" in text:
        raise ValueError("INVALID")
    if ext == "rtf":
        if not text.startswith("{\\rtf"):
            raise ValueError("INVALID")
        text = rtf_to_text(text)
    if ext == "html":
        text = plain_html(text)
    return [text], []


def summarize(pages, count):
    sentences = [
        (i + 1, s.strip())
        for i, page in enumerate(pages)
        for s in re.split(r"(?<=[.!?])\s+|\n+", page)
        if s.strip()
    ]
    tokens = [re.findall(r"[^\W\d_]{4,}", s.lower()) for _, s in sentences]
    freq = Counter(w for words in tokens for w in words)
    scores = [
        sum(freq[w] for w in set(words)) / max(1, len(words)) ** 0.5 for words in tokens
    ]
    best = sorted(range(len(scores)), key=scores.__getitem__, reverse=True)[:count]
    return [{"page": sentences[i][0], "text": sentences[i][1]} for i in sorted(best)]


def local_font():
    face = "Helvetica"
    for font in (
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "C:/Windows/Fonts/arial.ttf",
    ):
        if Path(font).is_file():
            pdfmetrics.registerFont(TTFont("Local", font))
            face = "Local"
            break
    return face


def write_pdf(text, target):
    c = canvas.Canvas(str(target), pagesize=(595, 842))
    face = local_font()
    for page in text.split("\f"):
        y = 790
        c.setFont(face, 11)
        for paragraph in page.splitlines() or [""]:
            for line in textwrap.wrap(paragraph, 78) or [""]:
                if y < 52:
                    c.showPage()
                    c.setFont(face, 11)
                    y = 790
                c.drawString(44, y, line)
                y -= 16
        c.showPage()
    c.save()


def write_book(text, target):
    epub = target.suffix == ".epub"
    with zipfile.ZipFile(target, "x") as z:
        z.writestr(
            "mimetype",
            "application/epub+zip"
            if epub
            else "application/vnd.oasis.opendocument.text",
        )
        if epub:
            z.writestr(
                "META-INF/container.xml",
                '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
            )
            z.writestr(
                "book.opf",
                '<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">docupilot</dc:identifier><dc:title>DocuPilot</dc:title><dc:language>und</dc:language><meta property="dcterms:modified">2026-01-01T00:00:00Z</meta></metadata><manifest><item id="book" href="text.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="book"/></spine></package>',
            )
            z.writestr(
                "text.xhtml",
                '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>DocuPilot</title></head><body><nav epub:type="toc"><ol><li><a href="#text">1</a></li></ol></nav><div id="text">'
                + "".join("<p>" + html.escape(x) + "</p>" for x in text.splitlines())
                + "</div></body></html>",
            )
        else:
            z.writestr(
                "META-INF/manifest.xml",
                '<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>',
            )
            z.writestr(
                "content.xml",
                '<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2"><office:body><office:text>'
                + "".join(
                    "<text:p>" + html.escape(x) + "</text:p>" for x in text.splitlines()
                )
                + "</office:text></office:body></office:document-content>",
            )


def convert_text(path, target, lang):
    pages, scanned = extract(path, lang)
    if any(not pages[i - 1].strip() for i in scanned):
        raise ValueError("OCR")
    text = "\f".join(pages)
    if not text.strip():
        raise ValueError("INVALID")
    ext = target.suffix
    if ext == ".pdf":
        write_pdf(
            plain_html(mistune.html(text)) if path.suffix == ".md" else text, target
        )
    elif ext == ".html":
        content = (
            mistune.create_markdown(escape=True)(text)
            if path.suffix == ".md"
            else "<pre>" + html.escape(text) + "</pre>"
        )
        target.write_text(
            """<!doctype html><meta charset=utf-8><meta http-equiv="Content-Security-Policy" content="default-src 'none'"><title>DocuPilot</title>"""
            + re.sub(r"<(?:img|a)\b[^>]*>|</a>", "", content),
            "utf8",
        )
    elif ext == ".docx":
        doc = Document()
        for line in text.splitlines():
            doc.add_paragraph(line)
        doc.save(target)
    elif ext in (".epub", ".odt"):
        write_book(text, target)
    else:
        target.write_text(text.replace("\f", "\n\n"), "utf8")


def compare(paths, opt):
    if all(p.suffix[1:] in PICTURES for p in paths):
        left, right = [picture(p).convert("RGB") for p in paths]
        if left.size != right.size:
            raise ValueError("DIMENSIONS")
        channels = ImageChops.difference(left, right).split()
        mask = ImageChops.lighter(ImageChops.lighter(*channels[:2]), channels[2]).point(
            lambda x: 255 if x > opt["threshold"] else 0
        )
        previews = []
        for im in (left.convert("L"), right.convert("L"), mask.copy()):
            im.thumbnail((960, 760))
            buf = io.BytesIO()
            im.save(buf, format="PNG")
            previews.append(base64.b64encode(buf.getvalue()).decode())
        return dict(images=previews, pixels=mask.histogram()[255], rows=[])

    def lines(path):
        raw = "\n".join(extract(path, opt["lang"])[0])
        if path.suffix == ".csv" and opt["key"]:
            table = csv.DictReader(io.StringIO(raw))
            keys = [x.strip() for x in opt["key"].split(",")]
            index = {}
            for row in table:
                k = tuple(row.get(x) for x in keys)
                if k in index or not all(k):
                    raise ValueError("KEY")
                index[k] = json.dumps(row, ensure_ascii=False, sort_keys=True)
            return [index[k] for k in sorted(index)]
        return raw.splitlines()

    a, b = map(lines, paths)
    if max(len(a), len(b)) > 20000:
        raise ValueError("LIMIT")

    def norm(s):
        s = " ".join(s.split()) if opt["spaces"] else s
        return s.casefold() if opt["fold"] else s

    rows = []
    for kind, i, j, k, end in difflib.SequenceMatcher(
        None, list(map(norm, a)), list(map(norm, b))
    ).get_opcodes():
        if kind == "equal":
            continue
        for n in range(max(j - i, end - k)):
            rows.append(
                [
                    i + n + 1 if i + n < j else None,
                    a[i + n] if i + n < j else "",
                    k + n + 1 if k + n < end else None,
                    b[k + n] if k + n < end else "",
                ]
            )
    return dict(rows=rows)
