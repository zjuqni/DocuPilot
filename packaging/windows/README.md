# DocuPilot 1.2.0 · Windows x64

The Windows installer includes standalone conversion programs. These programs are invoked through command lines, work locally and retain their own licenses. DocuPilot's Apache license applies to DocuPilot code. The Linux build uses system tools.

## Components and source

- [Release downloads](https://github.com/zjuqni/DocuPilot/releases/tag/v1.2.0) include source archives for the Windows tools. These are for developers. They are not required to install or run DocuPilot.
- MSYS2 UCRT64 packages include FFmpeg, Poppler, Tesseract with Spanish and English data, eSpeak NG, whisper.cpp, antiword, ImageMagick, librsvg, LibRaw and libraries. See `packages.json` for the build inputs and SHA-256 hashes and `sources.json` for the matching licenses and direct source archive links. Source packages include the MSYS2 PKGBUILD and patches. Build them in an MSYS2 UCRT64 environment with `makepkg-mingw`. The installer copies selected runtime files without modifying the binaries. Package notices are in `engines/share/licenses`.
- [Calibre 9.21.0](https://download.calibre-ebook.com/9.21.0/calibre-9.21.0.tar.xz) provides ebook-convert. The upstream source includes the Windows build files, dependency versions and hashes in bypy/sources.json. See [Calibre build tools](https://github.com/kovidgoyal/bypy) and the Calibre copyright notice here.
- [Whisper Tiny](https://huggingface.co/ggerganov/whisper.cpp/blob/main/ggml-tiny.bin) is the multilingual GGML model. See [Whisper](https://github.com/openai/whisper) and the included MIT license.
- Microsoft Edge WebView2 Runtime is included via the [Microsoft offline installer](https://developer.microsoft.com/microsoft-edge/webview2/). Microsoft licenses that runtime separately.
- Zstandard's command-line utility is used only during packaging.

To reproduce the selection, run `pnpm worker:build` on Windows in a source checkout with the dependencies described in [the Windows guide](https://github.com/zjuqni/DocuPilot/blob/v1.2.0/docs/WINDOWS.md). The build uses `packaging/windows/engines.py` and the Tauri NSIS configuration. You can replace the standalone programs with compatible builds in your local copy.
