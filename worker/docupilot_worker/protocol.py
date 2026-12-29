"""Private JSONL protocol for the bundled worker.

The original v1 path converts TXT copies into DOCX. The --workspace entry
point delegates v2 tasks to the document and media processing modules.
The packaged worker uses pypdf and excludes PyMuPDF.
"""

from __future__ import annotations

import json
import os
import sys
import uuid
import zipfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any, TextIO
from docx import Document


PROTOCOL_VERSION = 1
MAX_INPUT_BYTES = 32 * 1024 * 1024
_FIELDS = frozenset(
    {
        "protocolVersion",
        "jobId",
        "nonce",
        "operation",
        "inputArtifact",
        "outputArtifact",
    }
)
_RESERVED_ARTIFACT_STEMS = frozenset(
    {
        "CON",
        "PRN",
        "AUX",
        "NUL",
        *(f"COM{index}" for index in range(1, 10)),
        *(f"LPT{index}" for index in range(1, 10)),
    }
)


@dataclass(frozen=True)
class ConversionDescriptor:
    job_id: str
    nonce: str
    input_path: Path
    output_path: Path


def error(
    context: tuple[str, str] | None, code: str, safe_message: str
) -> dict[str, object]:
    response: dict[str, object] = {
        "type": "error",
        "code": code,
        "safeMessage": safe_message,
    }
    if context is not None:
        job_id, nonce = context
        response = {
            "protocolVersion": PROTOCOL_VERSION,
            "type": "error",
            "jobId": job_id,
            "nonce": nonce,
            "sequence": 1,
            "code": code,
            "safeMessage": safe_message,
        }
    return response


def _authenticated_context(value: Any) -> tuple[str, str] | None:
    if not isinstance(value, dict):
        return None
    job_id, nonce = value.get("jobId"), value.get("nonce")
    if not isinstance(job_id, str) or not isinstance(nonce, str):
        return None
    try:
        uuid.UUID(job_id)
    except ValueError:
        return None
    if len(nonce) != 64 or any(
        character not in "0123456789abcdef" for character in nonce
    ):
        return None
    return job_id, nonce


def _artifact_path(name: Any, expected: str, sandbox: Path) -> Path:
    """Only exact relative artifact IDs cross the native/worker boundary."""
    if (
        not isinstance(name, str)
        or name != expected
        or not name
        or name in {".", ".."}
        or name.strip() != name
        or any(character in name for character in "/\\\0")
        or Path(name).name != name
        or name.split(".", 1)[0].upper() in _RESERVED_ARTIFACT_STEMS
    ):
        raise ValueError("SANDBOX_PATH_INVALID")
    path = sandbox / name
    if path.is_symlink():
        raise ValueError("SANDBOX_PATH_INVALID")
    resolved = path.resolve(strict=False)
    try:
        resolved.relative_to(sandbox)
    except ValueError as exc:
        raise ValueError("SANDBOX_PATH_INVALID") from exc
    return resolved


def parse_descriptor(value: Any, sandbox_directory: Path) -> ConversionDescriptor:
    if not isinstance(value, dict) or frozenset(value) != _FIELDS:
        raise ValueError("DESCRIPTOR_INVALID")
    if (
        value.get("protocolVersion") != PROTOCOL_VERSION
        or value.get("operation") != "txt-to-docx"
    ):
        raise ValueError("OPERATION_UNAVAILABLE")
    job_id, nonce = value.get("jobId"), value.get("nonce")
    if not isinstance(job_id, str) or not isinstance(nonce, str):
        raise ValueError("DESCRIPTOR_INVALID")
    try:
        uuid.UUID(job_id)
    except ValueError as exc:
        raise ValueError("DESCRIPTOR_INVALID") from exc
    if len(nonce) != 64 or any(
        character not in "0123456789abcdef" for character in nonce
    ):
        raise ValueError("AUTHENTICATION_FAILED")
    sandbox = sandbox_directory.resolve(strict=True)
    input_path = _artifact_path(value.get("inputArtifact"), "input.txt", sandbox)
    output_path = _artifact_path(value.get("outputArtifact"), "result.docx", sandbox)
    if not input_path.is_file() or output_path.exists():
        raise ValueError("SANDBOX_PATH_INVALID")
    if input_path.stat().st_size > MAX_INPUT_BYTES:
        raise ValueError("INPUT_LIMIT_EXCEEDED")
    return ConversionDescriptor(
        job_id=job_id, nonce=nonce, input_path=input_path, output_path=output_path
    )


def write_docx(input_path: Path, output_path: Path) -> None:
    content = input_path.read_text(encoding="utf-8")
    document = Document()
    for line in content.splitlines() or [""]:
        document.add_paragraph(line)
    temporary = output_path.with_suffix(".docx.tmp")
    document.save(temporary)
    os.replace(temporary, output_path)


def process_line(line: str, sandbox_directory: Path) -> dict[str, Any]:
    context: tuple[str, str] | None = None
    try:
        payload = json.loads(line)
        context = _authenticated_context(payload)
        descriptor = parse_descriptor(payload, sandbox_directory)
        write_docx(descriptor.input_path, descriptor.output_path)
    except json.JSONDecodeError:
        return error(None, "JSON_INVALID", "The request is not valid JSON.")
    except UnicodeDecodeError:
        return error(
            context, "TXT_ENCODING_INVALID", "The copied text file is not UTF-8."
        )
    except ValueError as exc:
        return error(
            context, str(exc), "The request is not valid for this local worker."
        )
    except (OSError, zipfile.BadZipFile):
        return error(
            context, "WORKER_IO_FAILED", "The local conversion could not be completed."
        )
    return {
        "protocolVersion": PROTOCOL_VERSION,
        "type": "completed",
        "jobId": descriptor.job_id,
        "nonce": descriptor.nonce,
        "sequence": 1,
        "artifacts": ["result.docx"],
    }


def run(
    stdin: TextIO = sys.stdin,
    stdout: TextIO = sys.stdout,
    sandbox_directory: Path | None = None,
) -> None:
    sandbox = (sandbox_directory or Path.cwd()).resolve()
    for raw_line in stdin:
        line = raw_line.strip()
        if line:
            stdout.write(
                json.dumps(
                    process_line(line, sandbox),
                    ensure_ascii=False,
                    separators=(",", ":"),
                )
                + "\n"
            )
            stdout.flush()


if __name__ == "__main__":
    if sys.argv[1:] == ["--workspace"]:
        from docupilot_worker.tasks import main

        print(json.dumps(main(json.loads(sys.stdin.buffer.readline(16_000_000)))))
    else:
        run()
