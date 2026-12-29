import base64
import io
import shutil
from pathlib import Path

import pytest
from PIL import Image, ImageDraw
from pypdf import PdfWriter
from pypdf.generic import RectangleObject
from reportlab.pdfgen.canvas import Canvas
from docupilot_worker.documents import pdf
from docupilot_worker.tasks import run


@pytest.fixture(autouse=True)
def working_directory(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)


def task(op="fields", ext="pdf", **options):
    return run(
        dict(
            op=op,
            inputs=[ext],
            output="" if op == "fields" else "pdf",
            options=dict(lang="eng", quality=90, **options),
        )
    )


def sample(rotation=0):
    c = Canvas("plain.pdf", pagesize=(500, 700))
    c.drawString(25, 555, "Name")
    c.line(100, 550, 300, 550)
    c.showPage()
    c.showPage()
    c.save()
    writer = PdfWriter(clone_from="plain.pdf")
    writer.pages[1].cropbox = RectangleObject((38, 70, 401, 655))
    writer.pages[1].rotate(rotation)
    writer.write("in0.pdf")


def label(**kwargs):
    return dict(
        dict(
            page=2,
            kind="text",
            x=0.1,
            y=0.2,
            width=0.3,
            height=0.06,
            value="Café local",
        ),
        **kwargs,
    )


def signature():
    image = Image.new("RGBA", (100, 30), (0, 0, 0, 0))
    ImageDraw.Draw(image).line((0, 0, 99, 29), fill="black", width=3)
    buf = io.BytesIO()
    image.save(buf, format="PNG")
    return label(
        kind="signature",
        x=0.53,
        y=0.69,
        width=0.22,
        height=0.05,
        value=base64.b64encode(buf.getvalue()).decode(),
    )


@pytest.mark.skipif(not shutil.which("pdftocairo"), reason="Poppler required")
@pytest.mark.parametrize("angle", [0, 90, 180, 270])
def test_visible_marks_follow_crop_and_rotation(angle):
    sample(angle)
    original = Path("in0.pdf").read_bytes()
    task("fill", marks=[label(), signature()])
    assert original == Path("in0.pdf").read_bytes()
    output = pdf("result.pdf")
    assert "Café local" in output.pages[1].extract_text()
    assert "Café local" not in output.pages[0].extract_text()
    Path("result.pdf").replace("in0.pdf")
    render = task(formPage=2)
    image = Image.open(io.BytesIO(base64.b64decode(render["preview"]))).convert("L")
    for mark in [label(), signature()]:
        x, y, w, h = (mark[k] for k in ("x", "y", "width", "height"))
        crop = image.crop(
            (
                x * image.width,
                y * image.height,
                (x + w) * image.width,
                (y + h) * image.height,
            )
        )
        assert crop.getextrema()[0] < 80


@pytest.mark.skipif(not shutil.which("pdftocairo"), reason="Poppler required")
def test_flat_form_suggestions_are_optional():
    sample()
    preview = task(suggest=True)
    assert preview["pageCount"] == 2 and preview["formPage"] == 1
    assert any(abs(line["x"] - 0.2) < 0.01 for line in preview["suggestions"])
    assert not Path("result.pdf").exists()


def test_image_to_completed_form():
    Image.new("RGB", (650, 450), "white").save("in0.png")
    task("fill", "png", marks=[label(page=1)])
    assert "Café local" in pdf("result.pdf").pages[0].extract_text()


@pytest.mark.parametrize(
    "mark",
    [
        label(x=-0.001),
        label(width=1),
        label(page=3),
        label(value=" "),
        label(kind="signature", value="AA=="),
    ],
)
def test_invalid_mark_does_not_write(mark):
    sample()
    with pytest.raises((ValueError, OSError)):
        task("fill", marks=[mark])
    assert not Path("result.pdf").exists()


def test_export_reader_corrections():
    Path("in0.txt").write_text("Old")
    task("export-pdf", "txt", text="Texto corregido.")
    assert "Texto corregido." in pdf("result.pdf").pages[0].extract_text()
    assert Path("in0.txt").read_text() == "Old"


@pytest.mark.skipif(not shutil.which("pdftocairo"), reason="Poppler required")
def test_proof_is_private_until_explicit_save():
    sample()
    result = task("fields", proof=True, formPage=2, marks=[label(), signature()])
    assert result["proof"] and result["preview"]
    assert not Path("result.pdf").exists()
    assert "Café local" not in pdf("in0.pdf").pages[1].extract_text()
    task("fill", marks=[label(), signature()])
    Path("result.pdf").replace("in0.pdf")
    assert task("fields", formPage=2)["preview"] == result["preview"]
