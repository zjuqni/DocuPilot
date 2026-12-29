import os
from io import StringIO
import json
from pathlib import Path
import subprocess
import uuid
import zipfile

from docupilot_worker.protocol import process_line, run


def request(sandbox: Path, **overrides: object) -> str:
    data: dict[str, object] = {
        "protocolVersion": 1,
        "jobId": str(uuid.uuid4()),
        "nonce": "a" * 64,
        "operation": "txt-to-docx",
        "inputArtifact": "input.txt",
        "outputArtifact": "result.docx",
    }
    data.update(overrides)
    return json.dumps(data)


def test_txt_to_docx_is_real_office_zip_and_preserves_unicode(tmp_path: Path) -> None:
    (tmp_path / "input.txt").write_text("hola ñ\n<safe>&世界", encoding="utf-8")
    payload = json.loads(request(tmp_path))
    result = process_line(json.dumps(payload), tmp_path)
    assert result == {
        "protocolVersion": 1,
        "type": "completed",
        "jobId": payload["jobId"],
        "nonce": "a" * 64,
        "sequence": 1,
        "artifacts": ["result.docx"],
    }, result
    with zipfile.ZipFile(tmp_path / "result.docx") as archive:
        document = archive.read("word/document.xml").decode("utf-8")
        assert "hola ñ" in document and "&lt;safe&gt;&amp;世界" in document
        assert "[Content_Types].xml" in archive.namelist()


def test_descriptor_is_closed_authenticated_and_sandboxed(tmp_path: Path) -> None:
    (tmp_path / "input.txt").write_text("safe", encoding="utf-8")
    for data in [
        request(tmp_path, nonce="not-a-nonce"),
        request(tmp_path, inputArtifact="../outside.txt"),
        request(tmp_path, inputArtifact="input\\.txt"),
        request(tmp_path, inputArtifact="CON"),
        request(tmp_path, extra="rejected"),
        request(tmp_path, operation="pdf-to-docx"),
    ]:
        result = process_line(data, tmp_path)
        assert result["type"] == "error"
        assert str(tmp_path.parent) not in result["safeMessage"]


def test_authenticated_errors_echo_the_full_authentication_envelope(tmp_path: Path) -> None:
    (tmp_path / "input.txt").write_text("safe", encoding="utf-8")
    payload = json.loads(request(tmp_path, operation="pdf-to-docx"))
    result = process_line(json.dumps(payload), tmp_path)
    assert result == {
        "protocolVersion": 1,
        "type": "error",
        "jobId": payload["jobId"],
        "nonce": payload["nonce"],
        "sequence": 1,
        "code": "OPERATION_UNAVAILABLE",
        "safeMessage": "The request is not valid for this local worker.",
    }


def test_jsonl_runner_has_one_result_per_line(tmp_path: Path) -> None:
    (tmp_path / "input.txt").write_text("safe", encoding="utf-8")
    output = StringIO()
    run(StringIO(request(tmp_path) + "\nnot json\n"), output, tmp_path)
    results = [json.loads(line) for line in output.getvalue().splitlines()]
    assert [item["type"] for item in results] == ["completed", "error"]


def test_module_never_exposes_eval_or_shell_construction() -> None:
    source = (Path(__file__).parents[1] / "docupilot_worker" / "protocol.py").read_text(encoding="utf-8")
    assert "eval(" not in source
    assert "subprocess" not in source
    assert "PyMuPDF" in source  # explicit negative packaging guard documentation


def test_built_sidecar_converts_unicode_when_present(tmp_path: Path) -> None:
    sidecar = Path(__file__).parents[2] / "src-tauri" / "binaries" / ("docupilot-worker-x86_64-pc-windows-msvc.exe" if os.name == "nt" else "docupilot-worker-x86_64-unknown-linux-gnu")
    if not sidecar.is_file():
        return  # source-only unit runs do not manufacture a runtime launcher
    (tmp_path / "input.txt").write_text("sidecar ñ 世界", encoding="utf-8")
    completed = subprocess.run(
        [str(sidecar)], input=request(tmp_path) + "\n", text=True, capture_output=True, timeout=20, check=True, cwd=tmp_path
    )
    result = json.loads(completed.stdout)
    assert result["type"] == "completed", result
    with zipfile.ZipFile(tmp_path / "result.docx") as archive:
        assert "sidecar ñ 世界" in archive.read("word/document.xml").decode("utf-8")
