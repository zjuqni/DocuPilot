# DocuPilot

DocuPilot is an open-source desktop app for converting files, filling in forms, organizing folders, reading documents and comparing revisions. Files are processed locally. There is no account or remote document service. The interface is available in English and Spanish.

[Download v1.0.0](https://github.com/zjuqni/DocuPilot/releases/tag/v1.0.0) · [Español](../README.md) · [Conversion matrix](CAPABILITIES.md)

![DocuPilot running on Linux with the Spanish interface](linux-home.png)

## Windows x64

Download the [Windows installer](https://github.com/zjuqni/DocuPilot/releases/download/v1.0.0/DocuPilot_1.0.0_x64-setup.exe) and [Windows checksum](https://github.com/zjuqni/DocuPilot/releases/download/v1.0.0/SHA256SUMS-Windows.txt). In PowerShell, run `Get-FileHash .\DocuPilot_1.0.0_x64-setup.exe -Algorithm SHA256` and compare the result with the published checksum. Stop if verification fails. Open the installer and follow the prompts. The installer is unsigned and Windows may display a publisher warning.

Windows includes [24 built-in document and image conversions](WINDOWS.md), PDF tools and file organization. External engines for OCR, form previews, speech and multimedia are available on Linux only.

## CachyOS and Arch Linux

The x86-64 package was tested on CachyOS. On Arch Linux or CachyOS, download both the package and `SHA256SUMS` from the release. In the download directory run the following commands. Stop if verification fails.

```bash
sha256sum --check SHA256SUMS
sudo pacman -U ./docupilot-1.0.0-4-x86_64.pkg.tar.zst
docupilot
```

In **Ajustes**, select English. Drop a TXT file on Home, select Convert, choose TXT to PDF and check the destination. This conversion needs no optional tools.

The 50 Linux conversion routes include document, image, audio and video formats. Availability depends on [installed tools](DEPENDENCIES.md). Poppler supports page previews, Tesseract enables OCR and FFmpeg handles media. Speech transcription needs a local Whisper model. There is no macOS installer in this release.

## Working with files

Check exported documents for layout changes or missing images. Drawn signatures are visual annotations. Review OCR results before sharing. Organizing files and moving duplicates can change original paths after confirmation. Keep backups, especially before batch operations.

For other Linux x86-64 systems, see [build and contribution instructions](../CONTRIBUTING.md). DocuPilot is licensed under [Apache 2.0](../LICENSE).
