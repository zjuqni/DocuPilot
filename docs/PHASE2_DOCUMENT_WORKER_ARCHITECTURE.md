# Historical Windows worker design

This document describes the earlier Windows implementation. See [the current Linux architecture](ARCHITECTURE.md) for the public release.

`bundled-document-worker` and `external-pdf-provider` are intentionally distinct trust boundaries.

- The bundled worker receives one authenticated JSONL `txt-to-docx` request. The request has an exact schema, an opaque UUID and a 256-bit nonce. `inputArtifact` and `outputArtifact` are exact relative artifact IDs (`input.txt` and `result.docx`), never paths; both are resolved and revalidated under the native-created sandbox. It creates DOCX with the pinned `python-docx==1.2.0` dependency; it does not package or invoke PyMuPDF, MuPDF or pdf2docx.
- Native code copies the user file through an opened handle into a same-volume, per-job staging directory. It checks hash, size and modification time before and after the copy and re-analyzes the named source before execution. The worker never receives the original path.
- Native code independently inspects the DOCX container and `word/document.xml` before publishing, including the canonical content-types, package-relationships and WordprocessingML namespaces. It synchronizes the validated staged file before any move, and rejects a collision unless an explicit replace-with-backup policy was selected. On Windows the replacement path uses `ReplaceFileW` after a backup; interrupted publishing restores only a hash-verified, synchronized copied backup and records recovery attention rather than claiming rollback if restoration fails.
- An external PDF provider is never auto-discovered and never obtained from `PATH`. It is a user-selected canonical `.exe`, pinned by SHA-256 and validated for every use. Its versioned handshake contains only provider identity, declared PDF capabilities and license basis; persistence requires explicit consent. Tests use a synthetic `.exe` fixture only.

The packaged `docupilot-worker-x86_64-pc-windows-msvc.exe` is built reproducibly with `pnpm worker:build` and shipped as a Tauri external sidecar. Native execution uses `CreateProcessW` with an absolute application name, a Unicode-only environment, a bounded JSONL file pair and `PROC_THREAD_ATTRIBUTE_JOB_LIST`; the Job Object is attached at process creation. A generic Python interpreter is not an acceptable runtime substitute.
