# DocuPilot

**Convierte, organiza, rellena, compara y entiende tus documentos. Todo localmente.**

DocuPilot es una aplicación de escritorio de código abierto para trabajar con documentos sin subirlos a un servidor. Puedes convertir un archivo, rellenar un formulario escaneado o comparar dos versiones de un contrato desde la misma ventana. Funciona sin cuenta y tiene interfaz en español e inglés.

[Descargar para Linux](https://github.com/zjuqni/DocuPilot/releases/latest) · [Guía de uso](docs/LINUX.md) · [Formatos compatibles](docs/CAPABILITIES.md) · [English](docs/README.en.md)

![Pantalla de inicio de DocuPilot en Linux](docs/linux-home.png)

## ¿Qué puedo hacer con DocuPilot?

| Herramienta | Ejemplo |
| --- | --- |
| **Convertir** | Pasar un DOCX a PDF, combinar imágenes en un documento, girar páginas o dividir un PDF en varios archivos. |
| **Formularios** | Rellenar campos, escribir sobre un escaneo, añadir una firma visual y guardar una copia. |
| **Limpiar** | Revisar duplicados, recuperar archivos y ordenar hasta 500 documentos por lote con vista previa y opción de deshacer. |
| **Leer** | Extraer texto, buscar coincidencias, consultar un resumen con referencias a páginas o escuchar el texto. |
| **Comparar** | Encontrar cambios entre dos documentos, dos tablas CSV o dos imágenes y exportar el resultado. |

Hay [50 rutas de conversión](docs/CAPABILITIES.md). Algunas requieren [herramientas adicionales](docs/DEPENDENCIES.md), como Poppler para vistas previas, Tesseract para OCR y FFmpeg para audio y vídeo. La transcripción requiere un modelo local de Whisper. Inicio muestra las rutas disponibles en tu equipo.

## Instalar en CachyOS y Arch Linux

La versión 1.0.0 se probó en **CachyOS x86-64**. Descarga el paquete y `SHA256SUMS` desde la [versión 1.0.0](https://github.com/zjuqni/DocuPilot/releases/tag/v1.0.0). Abre una terminal en la carpeta donde guardaste ambos archivos y comprueba el paquete antes de instalarlo.

```bash
sha256sum --check SHA256SUMS
sudo pacman -U ./docupilot-1.0.0-4-x86_64.pkg.tar.zst
docupilot
```

Si la comprobación falla, descarta la descarga. El paquete incluye el procesador de documentos. Para usarlo no necesitas instalar Python, Node.js ni Rust.

**Primera conversión.** Arrastra un archivo de texto a Inicio, pulsa **Convertir**, elige **TXT a PDF** y revisa la carpeta de destino. Al terminar, abre la copia desde el resultado. Esta conversión funciona sin motores opcionales.

## Antes de trabajar con originales

- Las conversiones entre formatos de texto pueden cambiar el diseño o perder imágenes. Revisa el resultado, especialmente si utilizas OCR.
- Las firmas dibujadas son marcas visuales. La aplicación no certifica la identidad del firmante.
- Organizar y limpiar pueden mover los originales tras tu confirmación. Conserva una copia de seguridad. El historial local puede contener rutas de archivos. Consulta [privacidad y recuperación](docs/SECURITY.md).

## Compilar y colaborar

Si usas otra distribución Linux x86-64, revisa los [requisitos de compilación](docs/DEPENDENCIES.md). Esta versión no incluye instaladores de Windows o macOS.

```bash
git clone https://github.com/zjuqni/DocuPilot.git
cd DocuPilot
./scripts/build-linux.sh
./DocuPilot.sh
```

Puedes [comunicar un fallo](https://github.com/zjuqni/DocuPilot/issues/new/choose), proponer una mejora o enviar un cambio. Consulta la [guía de contribución](CONTRIBUTING.md), la [arquitectura](docs/ARCHITECTURE.md) y los [atajos de teclado](docs/ACCESSIBILITY.md).

## Licencia

Creado por [Juan Martinez](https://github.com/zjuqni). El código de DocuPilot se distribuye bajo [Apache 2.0](LICENSE). Las bibliotecas y herramientas externas conservan sus [licencias respectivas](THIRD_PARTY_NOTICES.md).
