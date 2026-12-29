"""Collect license texts from the locked Python runtime, including wheel notices."""

from importlib.metadata import distribution
from pathlib import Path

root = Path(__file__).resolve().parents[1]
with (root / "docs/WORKER_LICENSES.txt").open("w", encoding="utf8") as notices:
    for name in (
        "python-docx",
        "lxml",
        "typing-extensions",
        "pillow",
        "reportlab",
        "pypdf",
        "striprtf",
        "mistune",
        "defusedxml",
        "charset-normalizer",
    ):
        pkg = distribution(name)
        notices.write(f"\n\n===== {name} {pkg.version} =====\n")
        texts = [
            p
            for p in pkg.files or []
            if "license" in p.name.lower() and p.suffix.lower() in ("", ".txt", ".md")
        ]
        if not texts:
            raise ValueError(f"Missing license for {name}")
        for text in texts:
            notices.write(text.read_text(encoding="utf8"))
