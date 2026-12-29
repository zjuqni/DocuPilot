"""Page operations on the worker's private input copies."""

import re
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile

from PIL import Image
from pypdf import PdfReader, PdfWriter

from docupilot_worker.documents import (
    MAX_ARCHIVE_BYTES,
    MAX_PDF_PAGES,
    pdf,
    picture,
)


def page_indices(spec: str, count: int, *, rotate: bool = False) -> list[int]:
    """One-based inclusive ranges. Extraction preserves requested order and repeats."""
    if not isinstance(spec, str) or len(spec) > 300:
        raise ValueError("RANGE")
    if rotate and not spec.strip():
        return list(range(count))
    pages = []
    seen = set()
    for part in spec.split(","):
        match = re.fullmatch(r"([0-9]{1,3})(?:\s*-\s*([0-9]{1,3}))?", part.strip())
        if not match:
            raise ValueError("RANGE")
        start = int(match[1])
        end = int(match[2] or start)
        if not 1 <= start <= end <= count:
            raise ValueError("RANGE")
        for index in range(start - 1, end):
            if rotate and index in seen:
                continue
            if len(pages) == MAX_PDF_PAGES:
                raise ValueError("LIMIT")
            pages.append(index)
            seen.add(index)
    return pages


def _split(reader: PdfReader, out: Path, size: int):
    if type(size) is not int or not 1 <= size <= MAX_PDF_PAGES:
        raise ValueError("RANGE")
    count = len(reader.pages)
    total = 0
    with ZipFile(out, "x") as parts:
        for start in range(0, count, size):
            end = min(start + size, count)
            writer = PdfWriter()
            writer.append(reader, pages=(start, end))
            with BytesIO() as stream:
                writer.write(stream)
                total += stream.tell()
                if total > MAX_ARCHIVE_BYTES:
                    raise ValueError("LIMIT")
                stream.seek(0)
                if len(pdf(stream).pages) != end - start:
                    raise ValueError("INVALID")
                parts.writestr(
                    f"pages-{start + 1:03d}-{end:03d}.pdf", stream.getvalue()
                )


def _image_page(path: Path, quality: int):
    # Encode each photo before loading the next, keeping only compressed page data.
    with picture(path) as image:
        if image.mode == "RGB":
            page = image
        else:
            with image.convert("RGBA") as rgba:
                page = Image.new("RGB", rgba.size, "white")
                page.paste(rgba, mask=rgba.getchannel("A"))
        stream = BytesIO()
        page.save(stream, "PDF", quality=quality, resolution=max(page.size) * 72 / 842)
    stream.seek(0)
    return PdfReader(stream).pages[0]


def edit_pdf(op: str, paths: list[Path], out: Path, options: dict):
    expected = ".zip" if op == "split" else ".pdf"
    if not out or out.suffix != expected or not 1 <= len(paths) <= 50:
        raise ValueError("INVALID")
    if op == "images-pdf":
        quality = options["quality"]
        if type(quality) is not int or not 1 <= quality <= 100:
            raise ValueError("RANGE")
        if any(p.suffix not in (".png", ".jpg") for p in paths):
            raise ValueError("INVALID")
        writer = PdfWriter()
        for path in paths:
            writer.add_page(_image_page(path, quality))
    elif any(p.suffix != ".pdf" for p in paths):
        raise ValueError("INVALID")
    elif op == "merge":
        if len(paths) < 2:
            raise ValueError("INVALID")
        readers = []
        field_names = set()
        repeated = False
        count = 0
        for path in paths:
            reader = pdf(path)
            count += len(reader.pages)
            if count > MAX_PDF_PAGES:
                raise ValueError("LIMIT")
            names = (reader.get_fields() or {}).keys()
            repeated |= not field_names.isdisjoint(names)
            field_names.update(names)
            readers.append(reader)
        writer = PdfWriter()
        for index, reader in enumerate(readers, 1):
            # Unqualified keys also match child fields in pypdf. Namespace
            # every form when a merge contains ambiguous keys.
            if repeated and "/AcroForm" in reader.root_object:
                reader.add_form_topname(f"pdf{index}")
            writer.append(reader)
    else:
        if len(paths) != 1:
            raise ValueError("INVALID")
        reader = pdf(paths[0])
        if op == "split":
            _split(reader, out, options["blockSize"])
            return
        selected = page_indices(
            options.get("range", ""), len(reader.pages), rotate=op == "rotate"
        )
        if op == "rotate":
            angle = options["rotation"]
            if type(angle) is not int or angle not in (90, 180, 270):
                raise ValueError("RANGE")
            writer = PdfWriter(clone_from=reader)
            for index in selected:
                writer.pages[index].rotate(angle)
        elif op == "extract":
            writer = PdfWriter()
            writer.append(reader, pages=selected)
        else:
            raise ValueError("INVALID")
    writer.write(out)
