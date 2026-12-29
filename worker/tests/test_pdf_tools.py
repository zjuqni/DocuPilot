"""Temporary DOCUPILOT v2 fixtures for page editing and image assembly."""

from io import BytesIO
from pathlib import Path
from zipfile import ZipFile

import pytest
from docupilot_worker.documents import pdf
from docupilot_worker.pdf_tools import page_indices
from docupilot_worker.tasks import run
from PIL import Image
from pypdf import PdfWriter
from reportlab.pdfgen.canvas import Canvas


@pytest.fixture(autouse=True)
def private_files(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)


def sample():
    c = Canvas("in0.pdf", pagesize=(320, 500))
    for number in range(1, 6):
        c.drawString(30, 420, f"Page {number}")
        if number == 3:
            c.acroForm.textfield(name="name", x=40, y=150, value="Elena")
        c.showPage()
    c.save()
    return Path("in0.pdf").read_bytes()


def task(op, inputs=("pdf",), **options):
    return run(
        {
            "op": op,
            "inputs": inputs,
            "output": "zip" if op == "split" else "pdf",
            "options": {"quality": 90, **options},
        }
    )


def test_rotate_selected_pages_once_and_keep_interactive_fields():
    before = sample()
    task("rotate", rotation=90, range="2 - 4,3, 4")
    result = pdf("result.pdf")
    assert [p.rotation for p in result.pages] == [0, 90, 90, 90, 0]
    assert result.get_fields()["name"]["/V"] == "Elena"
    assert Path("in0.pdf").read_bytes() == before


@pytest.mark.parametrize("angle", [90, 180, 270])
def test_rotate_every_page_adds_to_existing_rotation(angle):
    sample()
    writer = PdfWriter(clone_from="in0.pdf")
    writer.pages[0].rotate(90)
    writer.write("oriented.pdf")
    Path("oriented.pdf").replace("in0.pdf")
    task("rotate", rotation=angle, range="")
    result = pdf("result.pdf")
    assert [p.rotation % 360 for p in result.pages] == [(angle + 90) % 360] + [
        angle
    ] * 4


@pytest.mark.parametrize("angle", [0, 45, -90, 360, True, 90.0])
def test_invalid_rotation(angle):
    sample()
    with pytest.raises(ValueError, match="RANGE"):
        task("rotate", rotation=angle)
    assert not Path("result.pdf").exists()


def test_extract_reorder_and_keep_fields():
    sample()
    task("extract", range="3,1-2,1")
    result = pdf("result.pdf")
    assert [p.extract_text().strip() for p in result.pages] == [
        "Page 3",
        "Page 1",
        "Page 2",
        "Page 1",
    ]
    assert result.get_fields()["name"]["/V"] == "Elena"


@pytest.mark.parametrize(
    "spec", ["", "-1", "0", "3-1", "1-6", "2,", "1 2", "2.5", "5" * 301]
)
def test_reject_invalid_page_ranges(spec):
    with pytest.raises(ValueError, match="RANGE"):
        page_indices(spec, 5)


def test_existing_page_limit_checked_before_copying():
    with pytest.raises(ValueError, match="LIMIT"):
        page_indices("1-300,1", 300)
    assert len(page_indices("1-300,1", 300, rotate=True)) == 300
    writer = PdfWriter()
    for _ in range(301):
        writer.add_blank_page(width=50, height=100)
    writer.write("in0.pdf")
    with pytest.raises(ValueError, match="LIMIT"):
        task("split", blockSize=10)
    assert not Path("result.zip").exists()


@pytest.mark.parametrize(
    "size,counts", [(1, [1] * 5), (2, [2, 2, 1]), (5, [5]), (300, [5])]
)
def test_split_complete_ordered_blocks_and_no_extra_form_values(size, counts):
    before = sample()
    assert task("split", blockSize=size)["output"] == "zip"
    with ZipFile("result.zip") as archive:
        assert archive.testzip() is None
        assert archive.namelist() == [
            f"pages-{start + 1:03d}-{min(start + size, 5):03d}.pdf"
            for start in range(0, 5, size)
        ]
        parts = [pdf(BytesIO(archive.read(p))) for p in archive.namelist()]
        assert [len(part.pages) for part in parts] == counts
        assert [
            page.extract_text().strip() for part in parts for page in part.pages
        ] == [f"Page {n}" for n in range(1, 6)]
        assert [bool(part.get_fields()) for part in parts] == [
            i == 2 // size for i in range(len(parts))
        ]
    assert Path("in0.pdf").read_bytes() == before


@pytest.mark.parametrize("size", [0, -1, 301, True, 1.5, "3"])
def test_split_invalid_block_size(size):
    sample()
    with pytest.raises(ValueError, match="RANGE"):
        task("split", blockSize=size)
    assert not Path("result.zip").exists()


def test_images_preserve_order_and_orientation_and_fill_transparency():
    image = Image.new("RGBA", (60, 80), (0, 0, 0, 0))
    image.paste((0, 0, 255, 255), (0, 0, 30, 80))
    image.save("in0.png")
    exif = Image.Exif()
    exif[274] = 6
    Image.new("RGB", (120, 40), "red").save("in1.jpg", exif=exif)
    originals = [Path(p).read_bytes() for p in ("in0.png", "in1.jpg")]
    task("images-pdf", inputs=["png", "jpg"], quality=95)
    result = pdf("result.pdf")
    assert len(result.pages) == 2
    first, second = [page.images[0].image for page in result.pages]
    assert first.size == (60, 80) and second.size == (40, 120)
    assert min(first.getpixel((53, 40))) > 245
    assert first.getpixel((7, 40))[2] > 245
    assert second.getpixel((10, 40))[0] > 245
    assert [Path(p).read_bytes() for p in ("in0.png", "in1.jpg")] == originals


def test_images_pdf_rejects_quality_out_of_bounds_and_other_formats():
    Image.new("RGB", (30, 40), "white").save("in0.png")
    with pytest.raises(ValueError, match="RANGE"):
        task("images-pdf", inputs=["png"], quality=101)
    sample()
    with pytest.raises(ValueError, match="INVALID"):
        task("images-pdf")
    assert not Path("result.pdf").exists()


def test_merge_same_field_names_remain_independent():
    for n, name in enumerate(("Carlos", "Elena")):
        c = Canvas(f"in{n}.pdf")
        c.acroForm.textfield(name="name", x=40, y=150, value=name)
        c.showPage()
        c.save()
    task("merge", inputs=["pdf", "pdf"])
    fields = pdf("result.pdf").get_fields()
    assert fields["pdf1.name"]["/V"] == "Carlos"
    assert fields["pdf2.name"]["/V"] == "Elena"
    Path("result.pdf").replace("in0.pdf")
    task("fill", values={"pdf1.name": "Sol"})
    fields = pdf("result.pdf").get_fields()
    assert fields["pdf1.name"]["/V"] == "Sol"
    assert fields["pdf2.name"]["/V"] == "Elena"
