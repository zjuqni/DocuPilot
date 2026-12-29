# Dependencias de DocuPilot

## Windows x64

El instalador incluye el procesador y un asistente para [activar los motores desde Ajustes](WINDOWS.md#activar-todas-las-funciones). Se requiere WebView2. La descarga opcional incluye [paquetes UCRT64 de MSYS2](../packaging/windows/packages.json), [Calibre, Zstandard y el modelo multilingüe Whisper Tiny](../packaging/windows/engines.py). Los paquetes se descargan desde sus distribuidores y conservan sus licencias. Los avisos de los paquetes MSYS2 se extraen en `%LOCALAPPDATA%\DocuPilot\engines\v1\share\licenses`. El instalador solicita versiones concretas. Si un distribuidor retira una versión se necesitará actualizar el manifiesto y verificar el nuevo archivo.

## Linux y CachyOS

La aplicación requiere GTK 3 y WebKitGTK 4.1. El paquete contiene el ejecutable Rust y el procesador auxiliar construido con PyInstaller. El usuario final puede abrir la aplicación sin Node, pnpm, Rust ni una instalación de Python para ese procesador. Para compilar se usan las herramientas de desarrollo de Tauri 2, base-devel, Rust estable mediante rustup, Node.js 24 o posterior con npm, pnpm 10, uv y Python 3.12. El script de compilación instala pnpm localmente si hace falta. Para empaquetar en Arch se utiliza makepkg. El entorno de pruebas gráficas usa WebKitWebDriver y DejaVu Sans. Para regenerar la muestra DOC con el script de pruebas se necesita LibreOffice Writer. La muestra ya se incluye en el proyecto.

## Compilar en Arch o CachyOS

Instala las herramientas que te falten. Si ya tienes Rust mediante rustup, conserva tu instalación. Usa el compilador estable para que el inventario pueda ejecutar `cargo +stable`.

```bash
sudo pacman -S --needed base-devel git webkit2gtk-4.1 librsvg libayatana-appindicator openssl nodejs npm rustup uv
rustup default stable
uv python install 3.12
```

Para compilar en otras distribuciones Linux x86-64 necesitas los paquetes de desarrollo de GTK 3, WebKitGTK 4.1, librsvg, libappindicator, OpenSSL y las herramientas de compilación de C y C++. El [flujo de integración](../.github/workflows/ci.yml) incluye los nombres de paquetes para Ubuntu 24.04.

## Motores opcionales

El siguiente comando instala los motores desde el sistema en Arch o CachyOS. Revisa los paquetes que te proponga pacman antes de instalar. Las funciones integradas, como TXT a PDF, se pueden utilizar sin este paso.

```bash
sudo pacman -S --needed ffmpeg libraw imagemagick libheif poppler librsvg antiword calibre tesseract tesseract-data-spa tesseract-data-eng espeak-ng whisper-cpp ttf-dejavu
```

| Función                                           | Herramientas                                                 |
| ------------------------------------------------- | ------------------------------------------------------------ |
| DOC antiguo a PDF y EPUB a MOBI                   | antiword y ebook-convert de Calibre, respectivamente         |
| PDF a imágenes, vista previa de formularios y OCR | pdftocairo de Poppler, Tesseract y paquetes de idioma        |
| HEIC, RAW y SVG                                   | magick con soporte HEIC, dcraw_emu de LibRaw y rsvg-convert  |
| Audio y vídeo                                     | ffmpeg y ffprobe con los códecs correspondientes             |
| Texto a voz                                       | espeak-ng y sus datos de voz                                 |
| Transcripción                                     | whisper-cli de whisper.cpp, modelo GGML multilingüe y ffmpeg |
| Texto Unicode a PDF                               | DejaVu Sans para ampliar la cobertura de caracteres          |

Rust busca en `/usr/bin` y después en el prefijo absoluto `DOCUPILOT_TOOLS` definido por el lanzador. La disponibilidad confirma presencia de los ejecutables, sin garantizar cada códec o idioma. Elige en Ajustes un archivo .bin de Whisper de confianza. Sin selección, se busca `share/ggml-tiny.bin` en el prefijo y luego `/usr/share/whisper.cpp/ggml-tiny.bin`. Reinicia o actualiza la detección desde Inicio al instalar motores.

El script opcional `./scripts/local-tools.sh --with-model` prepara OCR, voz, antiword, whisper.cpp y el modelo Tiny en `.local-tools/runtime/usr`. Requiere pacman, curl, bsdtar, sha256sum, red y un índice de paquetes vigente. Verifica los hashes de los paquetes y del modelo. Sin el argumento se omite el modelo. Para la exportación simple de EPUB, `./scripts/local-calibre.sh` prepara Calibre en `.local-tools/calibre` con el Python del sistema. Para otro equipo se recomienda el paquete del sistema. Los archivos de `.local-tools` quedan fuera del control de versiones y del instalador.

## Inventario

`pnpm licenses:check` compara el inventario de producción de pnpm, Cargo y Python con los manifiestos y bloqueos. `pnpm licenses:generate` actualiza el inventario y los avisos. `worker/.venv/bin/python scripts/worker-licenses.py` reúne textos de licencia de las bibliotecas Python. Estos controles no sustituyen la revisión de la distribución final. Los convertidores externos, sus voces y los pesos de Whisper no forman parte del paquete.
