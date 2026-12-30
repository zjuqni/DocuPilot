# DocuPilot para Windows x64

## Instalación

1. En la [versión 1.2.0](https://github.com/zjuqni/DocuPilot/releases/tag/v1.2.0), descarga `DocuPilot_1.2.0_x64-setup.exe` y `SHA256SUMS-Windows.txt`.
2. En PowerShell, abre la carpeta donde guardaste los dos archivos y comprueba la descarga.

```powershell
$esperado = ((Get-Content .\SHA256SUMS-Windows.txt -Raw) -split '\s+')[0]
$archivo = '.\DocuPilot_1.2.0_x64-setup.exe'
if ((Get-FileHash $archivo -Algorithm SHA256).Hash -ne $esperado) {
    throw 'El archivo no coincide con la suma publicada.'
}
```

3. Si la verificación termina sin errores, abre el instalador y sigue las indicaciones. El paquete se instala para tu usuario e incluye el procesador de documentos. Si falta Microsoft Edge WebView2, el instalador incluye una copia para instalarlo sin acceder a internet.
4. Abre **DocuPilot** desde Inicio. Arrastra un TXT con una frase de ejemplo, elige **Convertir → TXT a PDF**, revisa la carpeta y abre el resultado.

El instalador no tiene firma de editor Authenticode. Windows puede mostrar una advertencia de editor desconocido. No desactives las protecciones del equipo. La suma SHA-256 permite comparar el archivo con la descarga publicada.

## Primer inicio sin conexión

El único archivo que necesitas para instalar DocuPilot es `DocuPilot_1.2.0_x64-setup.exe`. Puedes llevarlo en una memoria USB a un equipo sin internet. Reserva 4 GB libres para los archivos temporales y la instalación. Los ZIP de código fuente son opcionales para desarrolladores.

1. Comprueba en **Inicio** que están disponibles las [50 conversiones](CAPABILITIES.md). **Ajustes → Motores de Windows** muestra el estado de los motores incluidos.
2. Para probar el OCR, abre **Leer** con una imagen de texto o un PDF escaneado y elige español, inglés o ambos.
3. Para generar subtítulos, abre **Convertir** con un audio, elige la transcripción y selecciona SRT o VTT. DocuPilot utiliza el modelo multilingüe Whisper Tiny incluido.

| Tarea                 | Ejemplos                                                                                                        |
| --------------------- | --------------------------------------------------------------------------------------------------------------- |
| Documentos            | DOC a PDF, EPUB a MOBI, PDF a JPG, PNG y SVG                                                                    |
| Formularios y lectura | Vista previa de páginas, líneas sugeridas sobre escaneos, OCR de imágenes y PDF                                 |
| Imágenes              | HEIC y SVG a JPG o PNG, RAW a JPG y GIF a MP4                                                                   |
| Audio y voz           | MP3, WAV, FLAC, M4A, OGG y AIFF, lectura en voz alta, exportación de voz y transcripción local a TXT, SRT o VTT |
| Vídeo                 | MP4 a AVI y AVI, MOV, MKV y WebM a MP4                                                                          |

También puedes convertir documentos e imágenes, combinar, girar, extraer y dividir páginas de PDF y organizar archivos. Trabaja en una carpeta local con permisos de escritura y soporte de enlaces físicos, como NTFS. Conserva copias de seguridad antes de reorganizar originales. Revisa el diseño, el OCR y los subtítulos antes de compartirlos.

## Actualización y reparación

Cierra DocuPilot y ejecuta el instalador nuevo. Las herramientas se instalan en la carpeta `engines` junto a `docupilot.exe`. DocuPilot usa esa carpeta aunque existan motores de la versión 1.1.0 en `%LOCALAPPDATA%\DocuPilot\engines\v1`. La actualización conserva la carpeta antigua.

Si falta una función, comprueba en Ajustes que el modelo de Whisper seleccionado siga disponible. Vuelve a ejecutar el instalador completo para recuperar archivos dañados o ausentes. Nunca reemplaces las herramientas con ejecutables de origen desconocido.

Los [motores de terceros](../packaging/windows/README.md) conservan sus licencias. Consulta los avisos en `engines\notices` y `engines\share\licenses`.

## Compilar desde el código fuente

La compilación requiere internet para obtener las dependencias, los motores verificados y WebView2. Usa Windows x64 con Visual Studio Build Tools para C++, Windows SDK, Rust estable MSVC, Node.js 24, pnpm 10, uv y Python 3.12. Desde la raíz del repositorio ejecuta en PowerShell los mismos pasos que en el [flujo de Windows](../.github/workflows/windows.yml).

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

## Verificación de la versión 1.2.0

El [flujo del instalador](https://github.com/zjuqni/DocuPilot/actions/runs/52638183306) comprueba una instalación nueva en Windows Server 2025, sin motores previos. Aplica reglas de bloqueo de red saliente al instalador, DocuPilot, el procesador y las herramientas de conversión. Compara los SHA-256 de los 3.563 archivos de los motores instalados con el inventario de la compilación y comprueba que la ventana y WebView2 responden.

Las 18 pruebas nativas pasaron. Ejecutan las 50 rutas sobre archivos sintéticos mediante el procesador instalado. Comprueban que cada original se conserve, el OCR en imagen y PDF, formularios escaneados, voz en español, subtítulos, organización y recuperación. El [flujo de motores](https://github.com/zjuqni/DocuPilot/actions/runs/52638183607) completó 108 pruebas del procesador por separado.

La prueba en máquina virtual no reproduce todos los clics ni cubre equipos físicos con Windows 10 y 11. El instalador no tiene firma Authenticode.

El SHA-256 del instalador de esta versión es `775e821fc5138ff1ae5f29ca8a659d7d44b064181ad5809a36d5ec2e18b940b1`.
