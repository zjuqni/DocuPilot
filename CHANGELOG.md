# Historial de versiones

## 1.2.0 · 30 de diciembre de 2026

- El instalador de Windows x64 incluye las 50 conversiones, OCR en español e inglés, voz, transcripción, audio, vídeo y WebView2. La instalación y el primer inicio funcionan sin conexión.
- Ajustes muestra el estado de los motores incluidos. Se retiró el descargador y se conserva la carpeta de motores de 1.1.0 al actualizar.
- La prueba del instalador comprueba los archivos instalados con SHA-256 y ejecuta las conversiones con reglas de bloqueo de tráfico saliente.
- Linux sigue utilizando los motores del sistema.

## 1.1.0 · 29 de diciembre de 2026

- Windows x64 comparte las 50 conversiones de Linux. Las 24 integradas funcionan sin la descarga opcional. **Ajustes → Motores de Windows → Instalar motores** activa las otras 26.
- OCR en español e inglés, vistas previas y sugerencias en formularios escaneados, voz, transcripción con subtítulos, audio y vídeo en Windows.
- Descargas verificadas con SHA-256, con progreso y reintento. Los motores trabajan en el equipo del usuario.
- Pruebas del instalador con documentos sintéticos y comprobación de los originales. Consulta las guías de [Windows](docs/WINDOWS.md) y [Linux](docs/LINUX.md).

## 1.0.0 · 29 de diciembre de 2026

Primera versión pública de DocuPilot para Linux y Windows x64. Disponible en español e inglés bajo la licencia Apache 2.0.

- Conversión por lotes con cola e historial. Windows incluye 24 rutas de documentos e imágenes. Linux llega a 50 rutas con los motores opcionales de documentos, imágenes, audio y vídeo.
- Unión, extracción, división y rotación de páginas PDF. Creación de PDF a partir de fotografías.
- Formularios interactivos y escaneados, perfiles locales cifrados, firmas visuales y vista previa.
- Detección de duplicados exactos, recuperación y organización reversible de hasta 500 archivos por lote.
- Lector con OCR, búsqueda, resumen extractivo y voz. Comparación de versiones de texto, tablas CSV e imágenes.

Consulta la [guía de Windows](docs/WINDOWS.md) para revisar los formatos y límites de esa edición. El paquete para Arch se verificó en CachyOS. La disponibilidad de algunas funciones depende de [motores opcionales](docs/DEPENDENCIES.md). Consulta las [limitaciones y las pruebas](docs/LINUX.md) antes de trabajar con documentos importantes.
