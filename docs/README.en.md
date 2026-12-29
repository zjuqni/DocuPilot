# DocuPilot

DocuPilot is an open-source desktop app for converting files, filling in forms, organizing folders, reading documents and comparing revisions. Files are processed locally. There is no account or remote document service. The interface is available in English and Spanish.

[Download v1.0.0](https://github.com/zjuqni/DocuPilot/releases/tag/v1.0.0) · [Español](../README.md) · [Conversion matrix](CAPABILITIES.md)

![DocuPilot running on Linux with the Spanish interface](linux-home.png)

## Get started

The x86-64 package was tested on CachyOS. On Arch Linux or CachyOS, download both the package and `SHA256SUMS` from the release. In the download directory run the following commands. Stop if verification fails.

```bash
sha256sum --check SHA256SUMS
sudo pacman -U ./docupilot-1.0.0-4-x86_64.pkg.tar.zst
docupilot
```

In **Ajustes**, select English. Drop a TXT file on Home, select Convert, choose TXT to PDF and check the destination. This conversion needs no optional tools.

The 50 conversion routes include document, image, audio and video formats. Availability depends on [installed tools](DEPENDENCIES.md). Poppler supports page previews, Tesseract enables OCR and FFmpeg handles media. Speech transcription needs a local Whisper model. Windows and macOS installers are unavailable in this release.

## Working with files

Check exported documents for layout changes or missing images. Drawn signatures are visual annotations. Review OCR results before sharing. Organizing files and moving duplicates can change original paths after confirmation. Keep backups, especially before batch operations.

For other Linux x86-64 systems, see [build and contribution instructions](../CONTRIBUTING.md). DocuPilot is licensed under [Apache 2.0](../LICENSE).
