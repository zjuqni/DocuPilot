# Corresponding-source and worker boundary notice

DocuPilot source is provided under Apache-2.0 in this repository. The current release closure contains no AGPL component. The standalone Python worker communicates only through private stdin JSON descriptors and stdout JSON Lines.

PyMuPDF is absent and is a hard release stop: any future bundled PyMuPDF release requires either a recorded commercial license or complete AGPL corresponding-source, build, notice, and source-offer compliance plus a boundary review. On Linux, converters are installed separately. The Windows distribution aggregates independent programs, run as separate processes. See [Windows component sources](packaging/windows/README.md) and the matching [release downloads](https://github.com/zjuqni/DocuPilot/releases/tag/v1.2.0) for corresponding sources, build recipes, patches and notices. The Windows engine manifest is separate from the application dependency closure.
