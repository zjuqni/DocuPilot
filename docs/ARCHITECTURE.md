# Arquitectura de escritorio

React y TypeScript presentan las cinco herramientas, el historial, los ajustes y la cola. Tauri 2 enlaza la interfaz con Rust mediante IPC local. El producto no necesita servidor HTTP, cuenta ni API remota. Vite y WebKitWebDriver son utilidades de desarrollo y pruebas.

## Recorrido de una operación

1. La interfaz pide a Rust analizar archivos. El análisis devuelve nombre, ruta canónica, extensión, tamaño, MIME, fechas y SHA-256. El registro compartido en `src/capabilities.json` identifica las 50 rutas. `src/engines.json` enumera los ejecutables auxiliares del flujo actual. `tool_status` determina las rutas que tienen los requisitos detectados. La matriz histórica de adaptadores describe el diseño original.
2. `src/features/DocumentTools.tsx` forma grupos, limita la concurrencia del lote a entre uno y cuatro trabajos y usa `src/lib/tools.ts` para invocar `run_tool`. El backend valida operación, formatos, cantidad, destino y opciones. Cada solicitud se ejecuta en un hilo de trabajo.
3. `src-tauri/src/workspace.rs` crea copias temporales con nombres generados, guarda la solicitud y ejecuta el binario vecino `docupilot-worker --workspace`. El protocolo JSONL v2 correlaciona la respuesta mediante un nonce. El modelo de voz a texto se resuelve en Rust. El protocolo anterior v1 de TXT a DOCX sigue separado.
4. `worker/docupilot_worker/tasks.py` despacha operaciones. `documents.py` extrae texto, analiza imágenes, genera documentos y coordina herramientas locales. `pdf_tools.py` valida rangos, gira, divide, une y extrae páginas y compone un PDF a partir de imágenes. `form_editor.py` trabaja en coordenadas relativas al área visible. Convierte los escaneos a PDF y compensa la rotación y el recorte de cada página al superponer marcas. La vista previa final usa el mismo generador que la exportación, dentro del directorio temporal. Las salidas pasan por validaciones de formato. Rust comprueba otra vez los originales, publica archivos sin reemplazar y devuelve resultados o errores a la interfaz.
5. `src-tauri/src/cleaner.rs` implementa escaneo, comparación por tamaño y hash, planes temporales, movimiento a recuperación y restauración. Es independiente del procesador de conversiones.
6. `src-tauri/src/organize.rs` genera una vista previa de rutas y conserva un plan de un solo uso en memoria. La confirmación vuelve a verificar los archivos, registra el lote en SQLite y mueve los originales a nombres temporales antes de publicar los destinos. Esto permite intercambios de nombres. Al deshacer, el diario indica dónde buscar cada archivo aunque la operación previa se haya interrumpido.

## Estado persistente

SQLite se ubica en el directorio local de datos de DocuPilot. Las migraciones añaden al esquema histórico tablas de salidas, solicitudes repetibles y recuperación. Los eventos y estados finales se actualizan juntos. Al arrancar se marcan como fallidos los trabajos activos interrumpidos y se depura el historial vencido con excepciones para recuperación, lotes de organización pendientes de deshacer y el diario de conversión. Los perfiles cifrados residen en el almacenamiento local de la vista web. Consulta [seguridad](SECURITY.md).

La compilación Linux usa un ejecutable Python 3.12 generado con PyInstaller, distribuido junto al ejecutable Rust. Los motores externos se ejecutan por separado. En Windows se conserva el código anterior de procesos y publicación. Los ejecutables externos del nuevo flujo están integrados para Linux.
