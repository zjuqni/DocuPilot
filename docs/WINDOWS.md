# DocuPilot para Windows x64

## Instalación

1. En la [versión 1.0.0](https://github.com/zjuqni/DocuPilot/releases/tag/v1.0.0), descarga `DocuPilot_1.0.0_x64-setup.exe` y `SHA256SUMS-Windows.txt`.
2. En PowerShell, abre la carpeta donde guardaste los dos archivos y comprueba la descarga.

```powershell
$esperado = ((Get-Content .\SHA256SUMS-Windows.txt -Raw) -split '\s+')[0]
$archivo = '.\DocuPilot_1.0.0_x64-setup.exe'
if ((Get-FileHash $archivo -Algorithm SHA256).Hash -ne $esperado) {
    throw 'El archivo no coincide con la suma publicada.'
}
```

3. Si la verificación termina sin errores, abre el instalador y sigue las indicaciones. El paquete se instala para tu usuario e incluye el procesador de documentos. Utiliza Microsoft Edge WebView2 y puede solicitar conexión para instalarlo si falta.
4. Abre **DocuPilot** desde Inicio. Arrastra un TXT con una frase de ejemplo, elige **Convertir → TXT a PDF**, revisa la carpeta y abre el resultado.

El instalador no tiene firma de editor Authenticode. Windows puede mostrar una advertencia de editor desconocido. No desactives las protecciones del equipo. La suma SHA-256 permite comparar el archivo con la descarga publicada.

## Funciones de la edición de Windows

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

La [matriz de 50 rutas](CAPABILITIES.md) corresponde a Linux con los motores opcionales disponibles. En Windows 1.0.0 no están integrados los convertidores externos, el OCR, las vistas previas con Poppler, la transcripción ni la síntesis de voz. Los campos interactivos de PDF se pueden editar sin la vista previa. Las conversiones de texto pueden cambiar el diseño.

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

## Verificación de la versión 1.0.0

La [prueba en Windows Server 2025](https://github.com/zjuqni/DocuPilot/actions/runs/52578092235) verificó la instalación, la apertura de una ventana que responde y el arranque de WebView2. El procesador instalado completó las 24 conversiones con archivos sintéticos. Una prueba nativa adicional comprobó la conversión de texto, la lectura del PDF y el tratamiento de nombres repetidos. La conexión de depuración de WebView2 no estuvo disponible para automatizar los controles de la interfaz. No se probaron equipos físicos con Windows 10 ni 11.

La etiqueta original `v1.0.0` corresponde a la primera entrega para Linux. Para reproducir el instalador utiliza el [código de la compilación de Windows](https://github.com/zjuqni/DocuPilot/tree/8410e3ec167d1c62685f783e230b2c19900932ca).
