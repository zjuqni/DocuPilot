# PyInstaller sidecar: build with `node scripts/build-worker.mjs`.
# `python-docx` is bundled; PyMuPDF, MuPDF and pdf2docx are deliberately absent.
a = Analysis(['docupilot_worker/protocol.py'], pathex=[], binaries=[], datas=[], hiddenimports=[])
pyz = PYZ(a.pure)
exe = EXE(pyz, a.scripts, name='docupilot-worker', console=True)
