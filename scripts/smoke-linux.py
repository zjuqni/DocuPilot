from pathlib import Path
import subprocess, urllib.request, json, time, os, base64, sys, tempfile

root = Path(__file__).resolve().parents[1]
os.chdir(root)
work = tempfile.TemporaryDirectory(prefix="docupilot-e2e-")
tmp = Path(work.name)
for d in ["data", "cache", "config"]:
    (tmp / d).mkdir()
exe = Path(
    os.environ.get("DOCUPILOT_EXE", "src-tauri/target/release/docupilot")
).absolute()
env = dict(
    os.environ,
    TAURI_WEBVIEW_AUTOMATION="true",
    XDG_DATA_HOME=str(tmp / "data"),
    XDG_CONFIG_HOME=str(tmp / "config"),
    XDG_CACHE_HOME=str(tmp / "cache"),
    DOCUPILOT_LANGUAGE="es",
)


def request(url, arg=None, method="POST"):
    req = urllib.request.Request(
        "http://127.0.0.1:46712/" + url,
        data=None if arg is None else json.dumps(arg).encode(),
        headers={"Content-Type": "application/json"},
        method=method,
    )
    try:
        with urllib.request.urlopen(req, timeout=150) as res:
            return json.load(res)["value"]
    except urllib.error.HTTPError as e:
        print(e.read()[:500])
        raise


p = subprocess.Popen(["WebKitWebDriver", "-p", "46712"], env=env)
session = None
try:
    time.sleep(0.5)
    session = request(
        "session",
        {
            "capabilities": {
                "alwaysMatch": {
                    "webkitgtk:browserOptions": {"binary": str(exe), "args": []}
                }
            }
        },
    )["sessionId"]
    request(f"session/{session}/timeouts", dict(script=140000))

    def js(body, async_=False):
        return request(
            f"session/{session}/execute/" + ("async" if async_ else "sync"),
            {"script": body, "args": []},
        )

    time.sleep(1.4)
    print(js("return document.body.innerText")[:900], flush=True)
    (tmp / "start.png").write_bytes(
        base64.b64decode(request(f"session/{session}/screenshot", method="GET"))
    )
    if "--record" in sys.argv:
        (root / "docs/linux-home.png").write_bytes((tmp / "start.png").read_bytes())
    import tempfile, hashlib

    sys.path.insert(0, str(Path("worker").resolve()))
    import runpy

    f = runpy.run_path("worker/tests/test_tools.py")

    def ipc(cmd, **kw):
        script = (
            "const done=arguments[0];window.__TAURI_INTERNALS__.invoke("
            + json.dumps(cmd)
            + ","
            + json.dumps(kw)
            + ").then(done,e=>done({error:e}))"
        )
        return js(script, True)

    settings = ipc("get_settings")
    settings["language"] = "es"
    print(ipc("save_settings", settings=settings))
    routes = ipc("tool_status")
    old = Path.cwd()
    report = []
    for op, cap in f["ROUTES"].items():
        if "--tools-only" in sys.argv:
            continue
        if op not in routes:
            report.append(dict(route=op, verified=False))
            continue
        with tempfile.TemporaryDirectory(dir=tmp) as d:
            os.chdir(d)
            ext = cap["inputFormats"][0]
            path = Path("original ñ." + ext).absolute()
            f["fixture"](path)
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            assets = ipc("analyze_paths", paths=[str(path)])
            start = time.monotonic()
            res = ipc(
                "run_tool",
                request=dict(
                    op=op,
                    assets=assets,
                    destination=d,
                    options={"voiceFormat": "wav", "transcript": "txt"},
                ),
            )
            elapsed = round(time.monotonic() - start, 3)
            if "path" not in res:
                print("FAIL", op, str(res)[:350], flush=True)
                report.append(dict(route=op, verified=False))
            else:
                output = Path(res["path"])
                if op == "audio-to-text":
                    assert "test" in output.read_text().lower(), output.read_text()
                assert output.exists() and res["job"]["state"] == "completed"
                assert digest == hashlib.sha256(path.read_bytes()).hexdigest()
                mime = ipc("analyze_paths", paths=[str(output)])[0]["detectedMime"]
                report.append(
                    dict(
                        route=op,
                        verified=True,
                        seconds=elapsed,
                        mime=mime,
                        original=digest,
                        output=res["hash"],
                    )
                )
                print("OK", op, mime, flush=True)
            os.chdir(old)
    if "--record" in sys.argv and report:
        (root / "docs/linux-validation.json").write_text(
            json.dumps(report, indent=2) + "\n"
        )

    from reportlab.pdfgen.canvas import Canvas
    from PIL import Image, ImageFont, ImageDraw
    from pypdf import PdfReader
    import wave

    assert len(report) == 50 or "--tools-only" in sys.argv

    def invoke(op, files, **options):
        paths = [str(tmp / name) for name in files]
        before = [hashlib.sha256(Path(p).read_bytes()).digest() for p in paths]
        result = ipc(
            "run_tool",
            request=dict(
                op=op,
                assets=ipc("analyze_paths", paths=paths),
                destination=str(tmp),
                options=options,
            ),
        )
        assert "error" not in result, (op, result)
        assert before == [hashlib.sha256(Path(p).read_bytes()).digest() for p in paths]
        return result

    if "audio-to-text" in routes and "--tools-only" not in sys.argv:
        with tempfile.TemporaryDirectory(dir=tmp) as d:
            os.chdir(d)
            f["fixture"](tmp / "audio.mp3")
            os.chdir(old)
        for fmt in ("vtt", "srt"):
            result = invoke("audio-to-text", ["audio.mp3"], lang="eng", transcript=fmt)
            transcript = Path(result["path"]).read_text()
            assert "-->" in transcript and "test" in transcript.lower()
            print(fmt, "OK", flush=True)

    im = Image.new("RGB", (620, 130), "white")
    ImageDraw.Draw(im).text(
        (18, 12),
        "Documento local",
        font=ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans.ttf", 55),
        fill="black",
    )
    im.save(tmp / "image.png")
    if "ocr" in routes:
        result = invoke("read", ["image.png"], lang="spa")
        assert "Documento local" in result["pages"][0]
        corrected = invoke(
            "export-pdf", ["image.png"], text="Documento local corregido"
        )
        assert (
            "Documento local corregido"
            in PdfReader(corrected["path"]).pages[0].extract_text()
        )
        print("OCR & READER PDF OK")
        if "text-to-audio" in routes:
            result = invoke(
                "export-wav", ["image.png"], text=result["pages"][0], lang="spa"
            )
            with wave.open(result["path"]) as stream:
                assert stream.getnframes() > 0
            assert invoke("speak", ["image.png"], text="Hola", lang="spa")["audio"]
            print("TTS OK")
    form = tmp / "form.pdf"
    c = Canvas(str(form))
    c.setFont("Helvetica-Bold", 20)
    c.drawString(60, 762, "Ficha de inscripción")
    c.setFont("Helvetica", 11)
    c.drawString(60, 735, "Taller de lectura   /   Solicitud de plaza")
    c.line(60, 710, 535, 710)
    c.drawString(60, 650, "Actividad")
    c.line(60, 620, 535, 620)
    c.drawString(60, 560, "Nombre")
    c.acroForm.textfield(name="name", x=60, y=520, width=340)
    c.drawString(60, 341, "Firma")
    c.line(60, 241, 290, 241)
    c.showPage()
    c.save()
    assert invoke("fields", [form])["fields"][0]["name"] == "name"
    if "pdf-to-png" in routes:
        suggestions = invoke("fields", [form], suggest=True, lang="spa")["suggestions"]
        assert len(suggestions) >= 2, suggestions
        image = invoke("fields", ["image.png"])
        assert image["preview"] and image["fields"] == []
        added = invoke(
            "fill",
            ["image.png"],
            marks=[
                dict(
                    kind="text",
                    page=1,
                    value="Sol",
                    x=0.1,
                    y=0.55,
                    width=0.1,
                    height=0.15,
                )
            ],
        )
        assert "Sol" in PdfReader(added["path"]).pages[0].extract_text()
        print("LINES & SCANNED FORM OK")
    result = invoke("fill", [form], values={"name": "Sol"})
    assert PdfReader(result["path"]).get_fields()["name"]["/V"] == "Sol"
    print("FORM OK")
    merged = invoke("merge", [form, form])["path"]
    assert len(PdfReader(merged).pages) == 2
    assert len(PdfReader(invoke("extract", [merged], range="2")["path"]).pages) == 1
    import io, zipfile

    assert {"pdf1.name", "pdf2.name"}.issubset(PdfReader(merged).get_fields())
    rotated = invoke("rotate", [merged], rotation=90, range="2")
    assert [p.rotation for p in PdfReader(rotated["path"]).pages] == [0, 90]
    assert ipc("retry_job", id=rotated["job"]["id"])["state"] == "completed"
    parts = invoke("split", [merged], blockSize=1)
    with zipfile.ZipFile(parts["path"]) as z:
        assert len(z.namelist()) == 2
        assert all(
            len(PdfReader(io.BytesIO(z.read(part))).pages) == 1 for part in z.namelist()
        )
    Image.new("RGB", (450, 900), "white").save(tmp / "second.jpg")
    album = invoke("images-pdf", ["image.png", "second.jpg"])
    a, b = PdfReader(album["path"]).pages
    assert a.mediabox.width > a.mediabox.height and b.mediabox.width < b.mediabox.height
    print("PDF TOOLS OK")
    print("ROTATE, SPLIT, IMAGE ALBUM & FORM MERGE OK")
    folder = tmp / "dup"
    folder.mkdir()
    for name in ["a.txt", "b.txt"]:
        (folder / name).write_text("Local")
    scan = ipc("scan_folder", root=str(folder), threshold=100)
    assert len(scan["duplicates"]) == 1
    entry = ipc("move_duplicate", id=next(iter(scan["duplicates"])))
    assert not (folder / "b.txt").exists(), entry
    assert ipc("restore_file", id=entry["id"]) is None
    assert (folder / "b.txt").read_text() == "Local"
    print("CLEAN OK")
    (folder / "a.txt").write_text("<b>Hello</b>")
    files = [folder / "a.txt", folder / "b.txt"]
    assert len(invoke("compare", files)["rows"]) == 1
    assert "&lt;b&gt;" in Path(invoke("report-html", files)["path"]).read_text()
    print("COMPARE OK")
    j = invoke("txt-to-pdf", [files[1]])["job"]
    repeated = ipc("retry_job", id=j["id"])
    assert repeated.get("state") == "completed", repeated
    assert ipc("forget_job", id=j["id"]) is None
    assert (tmp / "b.pdf").exists()
    print("REPEAT & HISTORY OK")
    if "text-to-audio" in routes and "wav-to-mp3" in routes:
        out = invoke("text-to-audio", [files[1]], voiceFormat="mp3")
        assert (
            ipc("analyze_paths", paths=[out["path"]])[0]["detectedMime"] == "audio/mpeg"
        )
        print("SPEECH MP3 OK")
    settings["namingPolicy"] = "ask"
    ipc("save_settings", settings=settings)
    first_copy = Path(tmp / "b.pdf").read_bytes()
    assert (
        Path(invoke("txt-to-pdf", [files[1]], numbered=True)["path"]).name
        == "b (2).pdf"
    )
    assert Path(tmp / "b.pdf").read_bytes() == first_copy
    print("NUMBERED COPY OK")
    settings["namingPolicy"] = "number"
    ipc("save_settings", settings=settings)

    def act(cmd, args):
        return js(
            "const done=arguments[0];window.__TAURI_INTERNALS__.invoke("
            + json.dumps(cmd)
            + ","
            + json.dumps(args)
            + ").then(()=>done(true),done)",
            True,
        )

    def until(predicate):
        for _ in range(100):
            if js("return Boolean(" + predicate + ")"):
                return
            time.sleep(0.1)
        raise AssertionError(predicate)

    def set_input(selector, value):
        js(
            "const x=document.querySelector("
            + json.dumps(selector)
            + ");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(x,"
            + json.dumps(value)
            + ");x.dispatchEvent(new Event('input',{bubbles:true}))"
        )

    js("document.querySelectorAll('.shortcuts button')[1].click()")
    until("document.querySelector('fieldset.tool')")
    act(
        "plugin:event|emit",
        dict(
            event="tauri://drag-drop",
            payload=dict(paths=[str(form)], position={"x": 500, "y": 300}),
        ),
    )
    until("document.querySelector('fieldset>button.button:enabled')")
    js("document.querySelector('fieldset>button.button').click()")
    until("document.querySelector('fieldset details')")
    js("document.querySelector('fieldset summary').click()")
    set_input("fieldset section>label input", "Ana de prueba")
    set_input("fieldset details input", "prueba")
    set_input("fieldset details input[type=password]", "ejemplo12345")
    js("document.querySelector('fieldset details button').click()")
    until("document.querySelector('details [role=status]').innerText==='Completado'")
    stored = js("return localStorage.getItem('docupilot.profile.prueba')")
    assert "Ana de prueba" not in stored and json.loads(stored)["ciphertext"]
    set_input("fieldset section>label input", "")
    set_input("fieldset details input[type=password]", "ejemplo12345")
    js("document.querySelectorAll('fieldset details button')[1].click()")
    until(
        "document.querySelector('fieldset section>label input').value==='Ana de prueba'"
    )
    print("PROFILE OK")
    if "pdf-to-png" in routes:
        until("document.querySelector('svg.paper image')")
        js("document.querySelector('.form-editor .line button.button').click()")
        until("document.querySelector('.mark-controls input')")
        set_input(".mark-controls input", "Texto de prueba")
        js("document.querySelectorAll('.form-editor .line button.button')[1].click()")
        until("document.querySelector('.signature-pad canvas')")
        js("""
           const canvas=document.createElement('canvas');
           canvas.width=240;canvas.height=80;
           const pen=canvas.getContext('2d');
           pen.lineWidth=3; pen.beginPath();pen.moveTo(5,52);pen.bezierCurveTo(110,2,25,98,180,26);pen.stroke();
           const file=document.querySelector('.signature-pad input[type=file]');
           canvas.toBlob(blob=>{
              const d=new DataTransfer();
              d.items.add(new File([blob],'sample.png',{type:'image/png'}));
              file.files=d.files;
              file.dispatchEvent(new Event('change',{bubbles:true}));
           })
        """)
        until("document.querySelector('.signature-pad button:last-of-type:enabled')")
        js("document.querySelector('.signature-pad button:last-of-type').click()")
        until("document.querySelectorAll('.placed-mark').length===2")
        js("document.querySelector('.review-toggle').click()")
        until("document.querySelector('img.proof')?.naturalWidth>0")
        js("document.querySelector('.form-editor').scrollIntoView({block:'start'})")
        time.sleep(0.4)
        if "--record" in sys.argv:
            (root / "docs/linux-forms.png").write_bytes(
                base64.b64decode(request(f"session/{session}/screenshot", method="GET"))
            )
        js(
            "document.querySelector('.form-editor').parentElement.querySelector(':scope > button.button').click()"
        )
        for _ in range(100):
            output = tmp / "form-filled (1).pdf"
            if output.exists():
                break
            time.sleep(0.1)
        assert output.exists(), js("return document.body.innerText.slice(-800)")
        pdf = PdfReader(output)
        assert "Texto de prueba" in pdf.pages[0].extract_text()
        assert pdf.get_fields()["name"]["/V"] == "Ana de prueba"
        assert len(pdf.pages[0].images) > 0
        print("VISIBLE MARKS & FIELDS OK")
    js(
        "Array.from(document.querySelectorAll('nav button')).find(b=>b.innerText.trim()==='Inicio').click()"
    )
    until("document.querySelector('.shortcuts')")
    file = tmp / "Ensayo.txt"
    file.write_text("Un ensayo de DocuPilot.\nDocumento local.", encoding="utf8")
    print(
        act(
            "plugin:event|emit",
            dict(
                event="tauri://drag-drop",
                payload=dict(paths=[str(file)], position={"x": 400, "y": 300}),
            ),
        )
    )
    time.sleep(0.4)
    js("document.querySelectorAll('.shortcuts button')[0].click()")
    time.sleep(0.3)
    js("document.querySelector('fieldset>button.button').click()")
    for _ in range(100):
        if (tmp / "Ensayo.pdf").exists():
            break
        time.sleep(0.1)
    assert (tmp / "Ensayo.pdf").exists()

    def button(label):
        expr = (
            "Array.from(document.querySelectorAll('button')).find(b=>b.innerText.trim()==="
            + json.dumps(label)
            + "&&b.offsetHeight&&!b.disabled)"
        )
        until(expr)
        js(expr + ".click()")

    button("Limpiar")
    button("Organizar y renombrar")
    until("document.querySelector('.workspace fieldset .tokens')")
    paths = [tmp / "Informe.pdf", tmp / "Notas.txt", tmp / "Portada.png"]
    for name, original in zip(paths, ["Ensayo.pdf", "Ensayo.txt", "image.png"]):
        name.write_bytes((tmp / original).read_bytes())
    originals = [p.read_bytes() for p in paths]
    time.sleep(0.3)
    act(
        "plugin:event|emit",
        dict(
            event="tauri://drag-drop",
            payload=dict(paths=list(map(str, paths)), position={"x": 450, "y": 320}),
        ),
    )
    until("document.body.innerText.includes('3 archivos')")
    set_input(".workspace fieldset .panel input", "{counter} - {name}")
    button("Ver cambios")
    until("document.querySelector('ol.name-list')")
    assert all(p.exists() for p in paths)
    js("document.querySelector('.workspace .tokens').scrollIntoView({block:'center'})")
    if "--record" in sys.argv:
        (root / "docs/linux-organize.png").write_bytes(
            base64.b64decode(request(f"session/{session}/screenshot", method="GET"))
        )
    button("Aplicar cambios")
    assert all(p.exists() for p in paths)
    button("Aplicar cambios")
    until("document.body.innerText.includes('Archivos organizados')")
    batch = ipc("name_batches")[0]
    assert len(batch["rows"]) == 3 and batch["phase"] == "applied"
    for row, content in zip(batch["rows"], originals):
        assert (
            Path(row["destination"]).read_bytes() == content
            and not Path(row["source"]).exists()
        )
    js("document.querySelector('.workspace fieldset details summary').click()")
    button("Deshacer lote")
    button("Deshacer lote")
    until("document.body.innerText.includes('Se restauraron las rutas')")
    assert [p.read_bytes() for p in paths] == originals and not ipc("name_batches")
    print("ORGANIZE PREVIEW, COMMIT AND UNDO OK")
    if any(not row["verified"] and row["route"] in routes for row in report):
        raise RuntimeError("Incomplete route coverage")
    print(sum(r["verified"] for r in report), "verified routes")
finally:
    if session:
        request("session/" + session, method="DELETE")
    p.terminate()
