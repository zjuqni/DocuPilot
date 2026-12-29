import hashlib
import json
import subprocess
from pathlib import Path

import pytest
from PIL import Image
from docx import Document
from reportlab.pdfgen.canvas import Canvas

from docupilot_worker.documents import external, binary, extract, pdf, write_pdf
from docupilot_worker.tasks import run

ROOT = Path(__file__).resolve().parents[2]
ROUTES = {
    r["id"]: r
    for r in json.loads((ROOT / "src/capabilities.json").read_text())["capabilities"]
}
ENGINES = json.loads((ROOT / "src/engines.json").read_text())
OPTIONS = dict(
    lang="eng",
    quality=90,
    range="2,1",
    values={},
    length=3,
    threshold=12,
    spaces=True,
    fold=True,
    key="",
    hashes=["aa", "bb"],
)


from PIL import Image, TiffImagePlugin as t


def make_dng(path):
    im = Image.new("I;16", (160, 128))
    im.putdata([(x + y + 1) * 120 for y in range(128) for x in range(160)])
    tags = t.ImageFileDirectory_v2()
    for tag, kind, value in [
        (262, 3, 32803),
        (271, 2, "DocuPilot"),
        (272, 2, "Fixture"),
        (33421, 3, (2, 2)),
        (33422, 1, bytes([0, 1, 1, 2])),
        (50706, 1, bytes([1, 4, 0, 0])),
        (50707, 1, bytes([1, 1, 0, 0])),
        (50708, 2, "DocuPilot Fixture"),
        (50714, 3, 0),
        (50717, 4, 65535),
        (50721, 10, tuple(t.IFDRational(int(i % 4 == 0), 1) for i in range(9))),
        (50728, 5, (t.IFDRational(1, 1),) * 3),
        (50778, 3, 21),
    ]:
        tags.tagtype[tag] = kind
        tags[tag] = value
    im.save(path, format="TIFF", tiffinfo=tags)


def fixture(path):
    ext = path.suffix[1:]
    text = "Prueba número uno.\nLocal files stay here."
    if ext == "raw":
        make_dng(path)
    elif ext == "doc":
        path.write_bytes((ROOT / "worker/tests/fixtures/word97.doc").read_bytes())
    elif ext == "mp3" and binary("espeak-ng").exists():
        external(
            "espeak-ng",
            "-v",
            "en",
            "-s",
            "130",
            "-w",
            "spoken.wav",
            "Hello, this is a simple reading test for our new program.",
        )
        external("ffmpeg", "-i", "spoken.wav", path)
    elif ext == "pdf":
        write_pdf(text + "\fOtra página.", path)
    elif ext == "docx":
        doc = Document()
        doc.add_paragraph(text)
        doc.add_table(1, 1).cell(0, 0).text = "Cell"
        doc.save(path)
    elif ext in ("odt", "epub"):
        from docupilot_worker.documents import write_book

        write_book(text, path)
    elif ext in ("txt", "md", "html", "rtf"):
        path.write_text(
            {
                "md": "# Hola\n" + text,
                "html": "<p>" + text + "</p>",
                "rtf": r"{\rtf1 Hi}",
            }.get(ext, text)
        )
    elif ext == "svg":
        path.write_text(
            '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="35"><circle cx="10" cy="10" r="5"/></svg>'
        )
    elif ext in ("jpg", "png", "bmp", "webp", "gif", "tiff", "heic"):
        im = Image.new("RGB", (60, 60), "gray")
        if ext == "heic":
            im.save("base.png")
            subprocess.run(
                [binary("magick"), "base.png", str(path)], check=True, capture_output=True
            )
        else:
            im.save(path)
    elif ext in (
        "mp3",
        "ogg",
        "wav",
        "aiff",
        "m4a",
        "flac",
        "mp4",
        "avi",
        "mov",
        "mkv",
        "webm",
    ):
        signal = (
            "color=gray:s=60x60:d=0.2"
            if ext in ("mp4", "avi", "mov", "mkv", "webm")
            else "anullsrc=d=0.25"
        )
        subprocess.run(
            [binary("ffmpeg"), "-loglevel", "error", "-f", "lavfi", "-i", signal, str(path)],
            check=True,
        )
    else:
        pytest.skip("No synthetic fixture for " + ext)


@pytest.mark.parametrize("op", ROUTES)
def test_routes(tmp_path, monkeypatch, op):
    monkeypatch.chdir(tmp_path)
    if op not in ENGINES or not all(binary(t).exists() for t in ENGINES[op]):
        pytest.skip("Dependency unavailable")
    ext = ROUTES[op]["inputFormats"][0]
    path = Path("in0." + ext)
    fixture(path)
    digest = hashlib.sha256(path.read_bytes()).digest()
    task = dict(
        op=op, inputs=[ext], output=ROUTES[op]["outputFormats"][0], options=OPTIONS
    )
    if op == "audio-to-text":
        model = binary("whisper-cli").parent.parent / "share/ggml-tiny.bin"
        if not model.exists() or not binary("espeak-ng").exists():
            pytest.skip("Model or synthetic voice unavailable")
        task["model"] = str(model)
    result = run(task)
    if op == "audio-to-text":
        assert "test" in Path("result.txt").read_text().lower()
    if op == "doc-to-pdf":
        assert "Documento creado" in pdf("result.pdf").pages[0].extract_text()
    assert Path("result." + result["output"]).stat().st_size > 0
    assert hashlib.sha256(path.read_bytes()).digest() == digest


def test_reader_comparison_pdf_tools(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    fixture(Path("in0.pdf"))
    task = dict(op="read", inputs=["pdf"], output="", options=OPTIONS)
    doc = run(task)
    assert all(s["text"] in doc["pages"][s["page"] - 1] for s in doc["summary"])
    run(dict(task, op="extract", output="pdf"))
    assert "Otra página" in extract(Path("result.pdf"))[0][0]
    Path("result.pdf").rename("in1.pdf")
    task.update(inputs=["pdf", "pdf"])
    assert run(dict(task, op="compare"))["rows"]
    run(dict(task, op="merge", output="pdf"))
    assert len(pdf(Path("result.pdf")).pages) == 4


def test_forms(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    c = Canvas("in0.pdf")
    c.acroForm.textfield(name="name", x=40, y=50)
    c.showPage()
    c.save()
    task = dict(op="fields", inputs=["pdf"], output="", options=OPTIONS)
    assert run(task)["fields"][0]["name"] == "name"
    run(
        dict(
            task,
            op="fill",
            output="pdf",
            options={**OPTIONS, "values": {"name": "Café"}},
        )
    )
    assert pdf(Path("result.pdf")).get_fields()["name"]["/V"] == "Café"
    assert pdf(Path("in0.pdf")).get_fields()["name"]["/V"] == ""


def test_csv_and_visual(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    for n in (0, 1):
        Path(f"in{n}.csv").write_text(f"id,value\n1,<script>\n2,{n}")
        Image.new("RGB", (3, 4), "white" if n else "black").save(f"in{n}.png")
    task = dict(
        op="compare", inputs=["csv", "csv"], output="", options={**OPTIONS, "key": "id"}
    )
    assert len(run(task)["rows"]) == 1
    run(dict(task, op="report-html", output="html"))
    assert "<script>" not in Path("result.html").read_text()
    assert run(dict(task, inputs=["png", "png"]))["pixels"] == 12
    Path("in0.csv").write_text("id,value\n1,a\n1,b")
    with pytest.raises(ValueError, match="KEY"):
        run(task)


def test_pdf_text_uses_portable_separators(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    fixture(Path("in0.pdf"))
    run(dict(op="pdf-to-txt", inputs=["pdf"], output="txt", options=OPTIONS))
    text = Path("result.txt").read_text()
    assert "Otra página" in text and "\f" not in text


def test_bad_pages_and_svg(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    fixture(Path("in0.pdf"))
    with pytest.raises(ValueError, match="RANGE"):
        run(
            dict(
                op="extract",
                inputs=["pdf"],
                output="pdf",
                options={**OPTIONS, "range": "0-4"},
            )
        )
    Path("in0.svg").write_text('<svg><image href="https://example.invalid/a"/></svg>')
    with pytest.raises(ValueError, match="INVALID"):
        run(dict(op="svg-to-png", inputs=["svg"], output="png", options=OPTIONS))
