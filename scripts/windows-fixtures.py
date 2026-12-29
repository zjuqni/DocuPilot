"""Build synthetic inputs for the installed Windows application."""
import os
from pathlib import Path
import runpy
import sys

from PIL import Image, ImageDraw, ImageFont

root = Path(sys.argv[1])
os.environ["DOCUPILOT_TOOLS"] = str(Path(os.environ["LOCALAPPDATA"]) / "DocuPilot/engines/v1")
tests = runpy.run_path("worker/tests/test_tools.py")
for op, cap in tests["ROUTES"].items():
    folder = root / op
    folder.mkdir()
    path = folder / ("Prueba ñ." + cap["inputFormats"][0])
    os.chdir(folder)
    temp = Path("source" + path.suffix)
    tests["fixture"](temp)
    temp.rename(path)

scan = Image.new("RGB", (1500, 580), "white")
draw = ImageDraw.Draw(scan)
font = ImageFont.truetype("arial.ttf", 72)
draw.text((80, 80), "Documento local 2026", fill="black", font=font)
draw.line((100, 380, 1000, 380), fill="black", width=4)
scan.save(root / "scan.png")
scan.save(root / "scan.pdf", resolution=144)
