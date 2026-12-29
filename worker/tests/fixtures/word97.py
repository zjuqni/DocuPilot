"""Recreate the DOC sample with LibreOffice Writer and a disposable profile."""

import os
from pathlib import Path
import subprocess
import tempfile


def main():
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        source = folder / "word97.txt"
        source.write_text(
            "Documento creado para las pruebas de DocuPilot.\n"
            + "".join(
                f"Sección {i}. Esta línea comprueba la lectura del documento antiguo.\n"
                for i in range(1, 31)
            ),
            encoding="utf8",
        )
        subprocess.run(
            [
                os.environ.get("SOFFICE", "soffice"),
                "-env:UserInstallation=" + (folder / "profile").as_uri(),
                "--headless",
                "--convert-to",
                "doc:MS Word 97",
                "--outdir",
                temp,
                str(source),
            ],
            check=True,
            cwd=temp,
            timeout=60,
        )
        destination = Path(__file__).with_suffix(".doc")
        destination.write_bytes(source.with_suffix(".doc").read_bytes())


if __name__ == "__main__":
    main()
