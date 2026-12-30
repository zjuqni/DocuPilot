# DocuPilot en CachyOS

DocuPilot convierte archivos, rellena formularios, organiza archivos, revisa duplicados, lee documentos y compara versiones. El procesamiento ocurre en el equipo. La versión 1.2.0 está disponible para Linux x86-64.

![Inicio en la aplicación de escritorio](linux-home.png)

## Abrir DocuPilot

Si instalaste el [paquete de la versión 1.2.0](https://github.com/zjuqni/DocuPilot/releases/tag/v1.2.0), abre DocuPilot desde el menú de aplicaciones o ejecuta `docupilot`. Si descargaste el código, revisa los [requisitos](DEPENDENCIES.md) y ejecuta lo siguiente en la raíz del proyecto.

```bash
./scripts/build-linux.sh
./DocuPilot.sh
```

El lanzador abre el binario compilado en español en el primer inicio y busca las herramientas auxiliares en el proyecto. Los ajustes guardados tienen prioridad. Para probarlo, arrastra un TXT a Inicio, pulsa **Convertir**, elige **TXT a PDF** y revisa la carpeta antes de iniciar. El nombre se numera si ya existe. Puedes cambiar el idioma, tema, destino, concurrencia y política de nombres en **Ajustes**.

## Uso diario

- **Convertir** admite lotes con una ruta común. Puedes suspender el inicio de archivos pendientes, continuar el lote o detenerlo. Cancela un proceso en curso desde la cola. Para unir PDF selecciona varios y ordénalos con las flechas. Para extraer páginas escribe, por ejemplo, `3, 1-2`. El audio se puede transcribir a TXT, SRT o VTT. Selecciona el idioma hablado o la detección automática. Para voz sintética, selecciona un TXT y elige WAV o MP3.
- **Formularios** abre PDF con o sin campos interactivos, JPG y PNG. Admite texto manual y firmas visuales. Para reutilizar valores guarda un perfil por nombre y contraseña de al menos diez caracteres. Solo se aplican campos de igual nombre. La contraseña no se puede recuperar. Revisa la copia antes de compartirla.
- **Limpiar** analiza hasta 50 000 archivos de una carpeta, muestra tamaños por extensión, archivos vacíos, antiguos o grandes y grupos idénticos. Filtra por nombre o ruta y revisa las páginas de 50 resultados, ordenadas por tamaño. Los avisos admiten filtros por tipo. Solo se mueven duplicados exactos confirmados. Conserva el archivo indicado como referencia. **Recuperación** permite devolver el duplicado a la ruta original o a otra carpeta del mismo sistema de archivos. Mover a recuperación aún ocupa espacio.
- **Leer** muestra texto editable y un resumen de frases extraídas del original con su página. Busca con Ctrl+F y recorre coincidencias con F3 y Mayús + F3. El contador muestra tu posición y **Aa** distingue mayúsculas de minúsculas. Puedes escuchar una selección o exportar las correcciones a TXT, Markdown, PDF de texto, WAV o MP3. El resumen corresponde al documento analizado. La vista previa de voz local usa hasta 1500 bytes y la exportación admite hasta 250 000 bytes. Las páginas PDF sin texto se intentan reconocer con OCR si hay herramientas disponibles.
- **Comparar** admite dos versiones de texto, documentos con texto extraíble, CSV con clave opcional única e imágenes de dimensiones iguales. Revisa las diferencias y exporta HTML, PDF para texto o CSV para tablas. Ajusta el umbral para ignorar pequeñas variaciones visuales.
- **Historial** permite repetir conversiones y olvidar registros. Repetir vuelve a comprobar el archivo de origen y numera la salida. Olvidar un registro conserva el archivo exportado.

## Organizar archivos sin perder sus nombres originales

1. En **Limpiar → Organizar y renombrar**, selecciona hasta 500 archivos. Abre **Revisar selección** para excluir los que quieras dejar intactos.
2. Prueba el patrón `{counter} - {name}` y agrupa por **Tipo de archivo**. Si el primer archivo se llama `Informe.pdf`, verás `Documentos/001 - Informe.pdf` dentro de su carpeta de origen. La extensión se añade automáticamente. Elige **Mantener carpeta actual** para cambiar solo los nombres.
3. Puedes agrupar por extensión, año o año y mes. Los campos `{date}`, `{year}` y `{month}` usan la última modificación en hora local. El patrón también admite `{type}` y `{ext}`. Evita usar separadores de ruta o iniciar el nombre con un punto.
4. Pulsa **Ver cambios**. La vista previa solo lee archivos. Si dos nombres coinciden o el destino está ocupado por otro archivo, ajusta el patrón y vuelve a revisar. **Aplicar cambios** pide confirmación y mueve los originales.
5. Para volver atrás, abre **Lotes reversibles**, revisa las rutas y confirma **Deshacer lote**. Si cambiaste varias veces los mismos archivos, empieza por el lote más reciente. La aplicación comprueba que los archivos sigan intactos y que los nombres originales estén disponibles. Las carpetas vacías que haya creado se conservan.

Si se interrumpe el proceso, vuelve a esta pantalla y busca **Recuperación pendiente**. Conserva los archivos ocultos `.docupilot-*` y la base local hasta finalizar la recuperación.

![Vista previa del renombrado de tres archivos y sus carpetas de destino](linux-organize.png)

## Preparar un PDF en Convertir

- **Girar PDF** rota 90°, 180° o 270° en sentido horario. Deja el rango vacío para girar todas las páginas o escribe `1-3, 5`. Si repites una página solo se gira una vez.
- **Dividir PDF** entrega un ZIP con bloques de 1 a 300 páginas. Si divides siete páginas en bloques de tres obtendrás tres PDF de tres, tres y una página. Los PDF del ZIP pueden sumar hasta 64 MB.
- **Imágenes a PDF** combina de 1 a 50 JPG y PNG. Ordena las páginas con las flechas y ajusta la calidad antes de exportar. Las zonas transparentes quedan blancas.
- Al unir formularios que comparten nombres de campo, DocuPilot distingue los campos de cada archivo mediante prefijos como `pdf1` y `pdf2`. Revisa las correspondencias antes de aplicar un perfil guardado.

## Rellenar un impreso o firmar una copia

1. Abre **Formularios**, elige un archivo y pulsa **Detectar campos**. Los controles interactivos del PDF aparecen sobre el editor.
2. Para un impreso escaneado, pulsa **Buscar líneas**. El detector propone líneas horizontales. Si Tesseract encuentra una etiqueta cercana, muestra el texto y su confianza de lectura. Elige una sugerencia o pulsa sobre la página para colocar texto. Cada marca se puede mover con el ratón o los controles de posición y ancho.
3. Si deseas añadir una firma, pulsa **Firma visual**. Dibuja en el recuadro o importa un PNG, preferiblemente con fondo transparente. Pulsa **Insertar firma** y ajusta su posición. La firma solo se utiliza para este documento. **Esta es una marca visual. No constituye una firma digital certificada.**
4. Revisa cada página con **Vista previa final**. Usa **Volver a editar** para corregirla. **Guardar PDF rellenado** exporta una copia. El texto manual y la firma forman parte del contenido de la página. Son independientes de los campos AcroForm.
5. Puedes colocar hasta 100 marcas entre todas las páginas. El texto de cada marca admite hasta 250 caracteres en una línea. Revisa las marcas largas y las sugerencias de OCR antes de exportar.

El editor permite saltar a una página y ampliar la vista previa final. Guarda hasta 30 cambios de marcas durante la edición. Deshacer y rehacer actúan en la página visible. Mientras dibujas la firma puedes deshacer hasta ocho trazos.

![Vista previa de un formulario de prueba con una marca y texto añadidos](linux-forms.png)

## Empaquetado

Hay dos opciones para CachyOS x86-64. Puedes utilizar el lanzador tras compilar el código. Para instalar el paquete generado en el sistema con pacman, ejecuta estos comandos desde la raíz. Continúa solo si la verificación termina correctamente.

```bash
cd release
sha256sum --check SHA256SUMS
sudo pacman -U ./docupilot-1.2.0-1-x86_64.pkg.tar.zst
docupilot
```

El paquete incluye la aplicación y su procesador. Las [herramientas externas y modelos](DEPENDENCIES.md) son opcionales y se detectan por separado. El menú de escritorio no usa la carpeta privada del proyecto. Se verificó el paquete extrayéndolo y ejecutando sus binarios con herramientas locales, sin instalarlo en el sistema. El archivo Debian se genera en `src-tauri/target/release/bundle/deb/`. Se compiló en CachyOS y no se ha certificado en Debian.

## Desarrollo y verificación

Consulta los [requisitos](DEPENDENCIES.md). Para reconstruir desde la raíz usa `./scripts/build-linux.sh`. El script instala las dependencias fijadas, compila el procesador y la aplicación, crea el paquete Debian y ejecuta makepkg si está disponible. Cierra la aplicación antes de reemplazar sus ejecutables. Para desarrollar con la ventana nativa utiliza lo siguiente.

```bash
export PATH="$PWD/.local-tools/node_modules/.bin:$HOME/.cargo/bin:$PATH"
[ ! -d "$PWD/.local-tools/runtime/usr" ] || export DOCUPILOT_TOOLS="$PWD/.local-tools/runtime/usr"
pnpm install --frozen-lockfile
pnpm worker:build
pnpm tauri dev
```

Para revisar el código y repetir las pruebas con la compilación de distribución ya preparada, usa la misma terminal. La prueba de escritorio necesita una sesión gráfica y WebKitWebDriver disponible en el puerto local 46712. Usa directorios temporales para la configuración, datos y muestras.

```bash
pnpm lint
pnpm format:check
pnpm test run
pnpm build
(cd src-tauri && cargo test --offline)
(cd worker && uv run --frozen pytest -q -rs)
pnpm licenses:check
pnpm brand:verify
worker/.venv/bin/python scripts/smoke-linux.py --record
pnpm capabilities:docs
```

La prueba acepta `DOCUPILOT_EXE` para comprobar otra copia del binario. Con `--record` regenera la captura y el registro de conversiones. Revisa el número de rutas disponibles porque las dependencias ausentes se omiten. Consulta la [matriz de 50 conversiones](CAPABILITIES.md), el [registro de verificación](linux-validation.json), la [arquitectura](ARCHITECTURE.md), las [precauciones](SECURITY.md) y el [uso con teclado](ACCESSIBILITY.md).

## Comprobaciones de esta entrega

Se aprobaron 64 pruebas de React y TypeScript, 92 de Rust y 108 de Python. También se comprobaron formato, lint, marca e inventario de licencias. Rust emitió advertencias de código sin uso, en particular en las rutas específicas de Windows.

El recorrido de escritorio se ejecutó sobre los binarios extraídos del paquete Arch y comparados byte a byte con la compilación. Las 50 rutas completaron una muestra cada una conservando el hash del original. Se probaron también OCR, voz, transcripción con subtítulos, manipulación de páginas, rellenado, comparación, recuperación, repetición y colisiones de nombres. Se probó la organización de tres archivos desde la vista previa hasta deshacer los cambios y se verificaron las operaciones de giro, división, combinación de imágenes y unión de formularios con nombres repetidos. En la interfaz se guardó un perfil, se comprobó que el valor de prueba no figuraba en claro en el registro y se recuperó con la contraseña. Se verificó que la copia guardada incluye el campo de perfil, el texto y la marca PNG. Las pruebas del procesador cubren las cuatro orientaciones del PDF con recorte y comparan el renderizado de la vista previa final con la copia exportada.

El SHA-256 del paquete Arch comprobado es `352e0df2c3b6369e0b04292d556d827ab2f1f0538bd8c754003d07c19a29bf76`. Las recompilaciones pueden generar un hash distinto.

## Alcance de la compilación

Esta entrega se ha verificado en CachyOS x86-64. Las conversiones de documentos reconstruyen texto y pueden perder diseño, tablas e imágenes. Antiword rechaza algunos archivos DOC muy cortos. Durante la prueba rechazó un documento de un párrafo exportado por Writer. En ese caso, abre el original en un procesador de textos y guarda una copia DOCX. El OCR puede omitir partes escaneadas en páginas que ya tienen texto. La detección visual propone líneas horizontales y puede confundirlas con separadores o bordes de tablas. Las vistas previas y la colocación de marcas requieren pdftocairo. El análisis de duplicados solo detecta archivos idénticos. La comparación de PDF y DOCX usa texto extraído. La pausa de lote deja terminar los procesos activos. Consulta la [guía de Windows](WINDOWS.md) para conocer las diferencias entre ediciones.
