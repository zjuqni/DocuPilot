"""Preview and place explicit additions on a copy of a PDF or scanned image."""

import base64
import io
import math
import os
import re
from pathlib import Path
from subprocess import SubprocessError

from PIL import Image
from pypdf import PdfReader, PdfWriter
from reportlab.lib.utils import ImageReader
from reportlab.pdfgen.canvas import Canvas

from docupilot_worker.documents import binary, external, pdf, picture, local_font


def prepare(path):
    if path.suffix == ".pdf":
        return path
    image = picture(path).convert("RGBA")
    background = Image.new("RGB", image.size, "white")
    background.paste(image, mask=image.getchannel("A"))
    target = Path("scan.pdf")
    background.save(target, resolution=max(image.size) * 72 / 842, quality=95)
    return target


def geometry(page):
    # Inverse display rotation. The preview uses the visible crop box.
    box = page.cropbox
    x, y, w, h = map(float, (box.left, box.bottom, box.width, box.height))
    if (
        not all(math.isfinite(v) for v in (x, y, w, h))
        or not 1 <= min(w, h) <= max(w, h) <= 20000
    ):
        raise ValueError("LIMIT")
    return {
        0: (w, h, (1, 0, 0, 1, x, y)),
        90: (h, w, (0, 1, -1, 0, x + w, y)),
        180: (w, h, (-1, 0, 0, -1, x + w, y + h)),
        270: (h, w, (0, -1, 1, 0, x, y + h)),
    }[page.rotation % 360]


def suggestions(image, lang):
    # Long dark horizontal runs are candidates, never accepted automatically.
    w, h = image.size
    pixels = image.convert("L").tobytes()
    runs = []
    pattern = re.compile(rb"[\x00-\x90]{" + str(max(16, w // 9)).encode() + rb",}")
    for y in range(int(h * 0.025), h):
        for match in pattern.finditer(pixels[y * w : (y + 1) * w]):
            x, end = match.span()
            if end - x > 0.82 * w or any(
                abs(y - b) < 0.015 * h and abs(x - a) < 0.04 * w
                for a, b, _ in runs[-12:]
            ):
                continue
            runs.append((x, y, end))
            if len(runs) >= 60:
                break
        if len(runs) >= 60:
            break
    words = []
    if runs and binary("tesseract").is_file():
        try:
            tsv = external(
                "tesseract", "preview.png", "stdout", "-l", lang, "--psm", "11", "tsv"
            )
            for line in tsv.decode().splitlines()[1:]:
                cells = line.split("\t", 11)
                if len(cells) == 12 and cells[0] == "5" and cells[-1].strip("_ .-"):
                    left, top, width, height = map(int, cells[6:10])
                    words.append(
                        (
                            left + width,
                            top + height,
                            cells[-1][:60],
                            int(float(cells[10])),
                        )
                    )
        except (SubprocessError, ValueError):
            pass
    result = []
    for x, y, end in runs:
        labels = [
            v for v in words if 0 <= x - v[0] < 0.24 * w and abs(y - v[1]) < 0.022 * h
        ][-4:]
        result.append(
            dict(
                x=x / w,
                y=y / h,
                width=(end - x) / w,
                label=" ".join(v[2] for v in labels),
                confidence=min((v[3] for v in labels), default=None),
            )
        )
    return result


def preview(path, reader, options):
    n = options.get("formPage", 1)
    if not 1 <= n <= len(reader.pages):
        raise ValueError("RANGE")
    w, h, _ = geometry(reader.pages[n - 1])
    result = dict(formPage=n, pageCount=len(reader.pages), pageWidth=w, pageHeight=h)
    if os.name != "posix" or not binary("pdftocairo").is_file():
        return result
    try:
        external(
            "pdftocairo",
            "-png",
            "-singlefile",
            "-cropbox",
            "-scale-to",
            "1400",
            "-f",
            str(n),
            "-l",
            str(n),
            path,
            "preview",
        )
        with Image.open("preview.png", formats=["PNG"]) as image:
            if options.get("suggest"):
                result["suggestions"] = suggestions(image, options["lang"])
            result["preview"] = base64.b64encode(
                Path("preview.png").read_bytes()
            ).decode()
    except (SubprocessError, OSError):
        # Keep existing AcroForm fields usable if rendering fails.
        pass
    return result


def apply_marks(writer, marks):
    if len(marks) > 100:
        raise ValueError("LIMIT")
    grouped = {}
    for mark in marks:
        n = mark["page"]
        if not 1 <= n <= len(writer.pages):
            raise ValueError("RANGE")
        grouped.setdefault(n, []).append(mark)
    for n, items in grouped.items():
        page = writer.pages[n - 1]
        width, height, matrix = geometry(page)
        stream = io.BytesIO()
        c = Canvas(stream, pagesize=(width, height))
        font = local_font()
        for mark in items:
            x, y, w, h = (mark[k] for k in ("x", "y", "width", "height"))
            if not (0 <= x < x + w <= 1.000001 and 0 <= y < y + h <= 1.000001):
                raise ValueError("INVALID")
            x, y, w, h = x * width, (1 - y - h) * height, w * width, h * height
            c.saveState()
            if mark["kind"] == "text":
                text = mark["value"]
                if (
                    not text.strip()
                    or len(text) > 250
                    or any(ord(ch) < 32 for ch in text)
                ):
                    raise ValueError("INVALID")
                c.setFont(font, h * 0.78)
                c.translate(x, y + h * 0.22)
                c.scale(w / max(0.01, c.stringWidth(text, font, h * 0.78)), 1)
                c.drawString(0, 0, text)
            elif mark["kind"] == "signature":
                raw = base64.b64decode(mark["value"], validate=True)
                with Image.open(io.BytesIO(raw), formats=["PNG"]) as im:
                    if (
                        im.width > 1600
                        or im.height > 800
                        or im.width * im.height > 800000
                    ):
                        raise ValueError("LIMIT")
                    image = im.convert("RGBA")
                    if not image.getbbox():
                        raise ValueError("INVALID")
                    c.drawImage(ImageReader(image), x, y, w, h, mask="auto")
            else:
                raise ValueError("INVALID")
            c.restoreState()
        c.showPage()
        c.save()
        page.merge_transformed_page(PdfReader(stream).pages[0], matrix)


def forms(path, target, options):
    path = prepare(path)
    reader = pdf(path)
    values = options.get("values", {})
    marks = options.get("marks", [])
    fields = []
    for key, field in (reader.get_fields() or {}).items():
        kind = field.get("/FT")
        if kind not in ("/Tx", "/Ch", "/Btn"):
            continue
        choices = field.get("/_States_") or field.get("/Opt") or []
        choices = [str(x[0] if isinstance(x, list) else x) for x in choices]
        if kind == "/Btn" and not choices:
            continue
        fields.append(
            dict(
                name=key,
                value=str(field.get("/V") or ""),
                choices=choices,
                required=bool(field.get("/Ff", 0) & 2),
            )
        )
    proof = not target and options.get("proof", False)
    if proof:
        target = Path("proof.pdf")
    elif not target:
        return {"fields": fields, **preview(path, reader, options)}
    if (not marks and not values) or set(values) - {f["name"] for f in fields}:
        raise ValueError("INVALID")
    for f in fields:
        value = values.get(f["name"], f["value"])
        if (
            not isinstance(value, str)
            or len(value) > 10000
            or (f["required"] and value in ("", "/Off"))
        ):
            raise ValueError("REQUIRED")
        if f["choices"] and value and value not in f["choices"]:
            raise ValueError("INVALID")
    writer = PdfWriter(clone_from=reader)
    if values:
        writer.update_page_form_field_values(None, values, auto_regenerate=False)
    if marks:
        apply_marks(writer, marks)
    writer.write(target)
    check = pdf(target).get_fields()
    if any(str(check[k].get("/V", "")) != v for k, v in values.items()):
        raise ValueError("INVALID")
    if proof:
        rendered = preview(target, pdf(target), options)
        if not rendered.get("preview"):
            raise ValueError("DEPENDENCY")
        return {"fields": fields, "proof": True, **rendered}
    return {}
