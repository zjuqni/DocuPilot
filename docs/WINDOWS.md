# DocuPilot para Windows x64

## Instalación

1. En la [versión 1.1.0](https://github.com/zjuqni/DocuPilot/releases/tag/v1.1.0), descarga `DocuPilot_1.1.0_x64-setup.exe` y `SHA256SUMS-Windows.txt`.
2. En PowerShell, abre la carpeta donde guardaste los dos archivos y comprueba la descarga.

```powershell
$esperado = ((Get-Content .\SHA256SUMS-Windows.txt -Raw) -split '\s+')[0]
$archivo = '.\DocuPilot_1.1.0_x64-setup.exe'
if ((Get-FileHash $archivo -Algorithm SHA256).Hash -ne $esperado) {
    throw 'El archivo no coincide con la suma publicada.'
}
```

3. Si la verificación termina sin errores, abre el instalador y sigue las indicaciones. El paquete se instala para tu usuario e incluye el procesador de documentos. Utiliza Microsoft Edge WebView2 y puede solicitar conexión para instalarlo si falta.
4. Abre **DocuPilot** desde Inicio. Arrastra un TXT con una frase de ejemplo, elige **Convertir → TXT a PDF**, revisa la carpeta y abre el resultado.

El instalador no tiene firma de editor Authenticode. Windows puede mostrar una advertencia de editor desconocido. No desactives las protecciones del equipo. La suma SHA-256 permite comparar el archivo con la descarga publicada.

## Activar todas las funciones

1. Abre **Ajustes → Motores de Windows → Instalar motores**. Confirma la descarga de unos 750 MB. Reserva 4 GB libres mientras se descargan y extraen los paquetes.
2. Espera al mensaje de instalación completa. Vuelve a **Inicio** y comprueba que aparecen las 50 conversiones. Si habías seleccionado otro modelo de Whisper, asegúrate de que el archivo sigue disponible.
3. Prueba **Leer** con una imagen de texto y elige español, inglés o ambos. Para generar subtítulos, selecciona **Convertir** con un audio, elige la transcripción y selecciona SRT o VTT.

La [lista de conversiones](CAPABILITIES.md) es la misma que en Linux. Los motores añaden 26 rutas a las 24 de base y habilitan funciones en otras herramientas.

| Tarea                 | Qué se activa                                                                                                   |
| --------------------- | --------------------------------------------------------------------------------------------------------------- |
| Documentos            | DOC a PDF, EPUB a MOBI, PDF a JPG, PNG y SVG                                                                    |
| Formularios y lectura | Vista previa de páginas, líneas sugeridas sobre escaneos, OCR de imágenes y PDF                                 |
| Imágenes              | HEIC y SVG a JPG o PNG, RAW a JPG y GIF a MP4                                                                   |
| Audio y voz           | MP3, WAV, FLAC, M4A, OGG y AIFF, lectura en voz alta, exportación de voz y transcripción local a TXT, SRT o VTT |
| Vídeo                 | MP4 a AVI y AVI, MOV, MKV y WebM a MP4                                                                          |

La descarga utiliza MSYS2, GitHub y Hugging Face. El instalador comprueba el SHA-256 de cada archivo antes de extraerlo. Después puedes procesar documentos sin conexión. Los [motores de terceros](DEPENDENCIES.md) conservan sus respectivas licencias. Las conversiones pueden modificar el diseño y el reconocimiento puede cometer errores. Revisa el resultado antes de compartirlo.

### Reintentar o quitar los motores

Si la descarga se interrumpe, verifica la conexión y el espacio disponible. Vuelve a pulsar **Instalar motores**. El instalador reutiliza las descargas verificadas. Si faltan funciones, cierra y vuelve a abrir la aplicación para repetir la detección.

Los motores se guardan por usuario en `%LOCALAPPDATA%\DocuPilot\engines\v1`. Para retirarlos, cierra DocuPilot y elimina solo la carpeta `%LOCALAPPDATA%\DocuPilot\engines`, que también contiene la caché de descarga. Puedes volver a instalarlos desde Ajustes. Conserva las demás carpetas de datos, especialmente si tienes archivos pendientes de recuperación.

## Funciones sin la descarga opcional

El instalador incluye 24 rutas de conversión. Se pueden usar sin instalar Python, Office ni motores multimedia.

| Entrada    | Salidas               |
| ---------- | --------------------- |
| DOCX       | PDF, ODT              |
| PDF        | DOCX, TXT, HTML, EPUB |
| EPUB, HTML | PDF                   |
| TXT        | PDF, DOCX             |
| Markdown   | HTML, PDF             |
| RTF        | DOCX                  |
| ODT        | DOCX, PDF             |
| JPG        | PNG, WebP             |
| PNG        | JPG, WebP             |
| WebP       | JPG                   |
| TIFF       | JPG, PDF              |
| BMP        | JPG                   |
| GIF        | WebP                  |

También hay herramientas para unir, girar, extraer y dividir páginas de PDF. Para trabajar con originales usa una carpeta local con permisos de escritura y soporte de enlaces físicos, como NTFS. Conserva copias de seguridad antes de reorganizar archivos.

Puedes editar los campos interactivos de PDF sin vista previa.

## Compilar desde el código fuente

Usa Windows x64 con Visual Studio Build Tools para C++, Windows SDK, Rust estable MSVC, Node.js 24, pnpm 10, uv y Python 3.12. Desde la raíz del repositorio ejecuta en PowerShell los mismos pasos que en el [flujo de Windows](../.github/workflows/windows.yml).

```powershell
$env:PYTHONUTF8 = '1'
uv python install 3.12
pnpm install --frozen-lockfile
pnpm worker:build
pnpm licenses:check
worker/.venv/Scripts/python.exe scripts/worker-licenses.py
worker/.venv/Scripts/python.exe scripts/distribution-licenses.py
pnpm tauri build --ci --bundles nsis
```

El instalador se genera en `src-tauri/target/release/bundle/nsis/`. El recorrido automatizado instala el paquete en un entorno temporal de GitHub Actions y prueba las conversiones con archivos sintéticos.

## Verificación de la versión 1.1.0

El [flujo de instalación](https://github.com/zjuqni/DocuPilot/actions/runs/52633665854) instala el paquete y los motores en Windows Server 2025, abre la aplicación y comprueba que la ventana y WebView2 responden. Desde Rust se ejecutan las 50 conversiones con el procesador instalado y se verifica que los originales no cambian. También se comprueban el OCR de una imagen y un PDF, los formularios escaneados, la voz en español y los subtítulos. El [flujo de motores](https://github.com/zjuqni/DocuPilot/actions/runs/52633570005) completó 108 pruebas del procesador con las dependencias descargadas.

Las pruebas usan archivos sintéticos y cubren una muestra por conversión. WebView2 no ofreció la conexión de depuración para automatizar los clics. Las 18 pruebas nativas se ejecutaron desde Rust e incluyen la organización y recuperación de archivos. No se probaron equipos físicos con Windows 10 ni 11.

El SHA-256 del instalador de esta versión es `d735e14ec40c7ea7d4728c437658b9999e353aae7c62f78286eaeb401dc425ad`.
