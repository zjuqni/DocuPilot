import { readFileSync, writeFileSync } from 'node:fs';
import { format } from 'prettier';

const read = (file) => JSON.parse(readFileSync(file, 'utf8'));
const { capabilities } = read('src/capabilities.json');
const engines = read('src/engines.json');
const evidence = new Map(read('docs/linux-validation.json').map((row) => [row.route, row]));
const sample = {
  docx: 'párrafo y tabla',
  doc: 'Word 97 sintético',
  pdf: '2 páginas',
  txt: 'UTF-8 con tilde',
  md: 'encabezado y párrafo',
  epub: 'libro simple',
  odt: 'texto simple',
  html: 'párrafo',
  rtf: 'texto simple',
  svg: 'círculo',
  raw: 'DNG generado',
  mp3: 'voz sintética en inglés',
};
function options(c) {
  const out = c.outputFormats[0];
  if (c.id === 'audio-to-text') return 'Idioma y formato';
  if (c.id === 'text-to-audio') return 'Idioma, velocidad y formato';
  if (['jpg', 'webp', 'mp4'].includes(out)) return 'Calidad';
  if (c.inputFormats[0] === 'pdf' && !['png', 'svg'].includes(out)) return 'Idioma de OCR';
  return 'Destino';
}
const rows = capabilities
  .map((c, i) => {
    const test = evidence.get(c.id);
    if (!test || !engines[c.id]) throw new Error('Falta la ruta ' + c.id);
    const ext = c.inputFormats[0];
    const fixture =
      sample[ext] ??
      (c.category.startsWith('video') ? 'vídeo gris' : c.category.startsWith('audio') ? 'silencio' : 'imagen gris');
    const tools = engines[c.id].join(', ') || 'Integrado';
    return (
      '| ' +
      [
        i + 1,
        '`' + c.id + '`',
        c.inputFormats.join(', '),
        c.outputFormats.join(', '),
        tools,
        options(c),
        ext + ' · ' + fixture,
        test.verified ? 'Sí · ' + test.mime : 'Sin verificar',
      ].join(' | ') +
      ' |'
    );
  })
  .join('\n');
const md = `# Conversiones en Windows y Linux

Ambas plataformas usan el mismo catálogo. Consulta cómo activar los motores y comprobar la instalación en [Windows](WINDOWS.md) y [Linux](DEPENDENCIES.md). La columna de verificación recoge los resultados de Linux. La [guía de Windows](WINDOWS.md) enlaza las pruebas de su instalador.

La última prueba ejecutó ${[...evidence.values()].filter((t) => t.verified).length} de ${capabilities.length} rutas con éxito en CachyOS x86-64. Cada fila usa una muestra del primer formato de entrada y la salida predeterminada. El estado exige una tarea completada, una salida publicada y el mismo SHA-256 del original al finalizar. El MIME procede del analizador local. Esta prueba cubre una muestra por ruta. La fidelidad con archivos de producción depende de su contenido.

El [registro de la prueba](linux-validation.json) incluye tiempos y hashes. Los datos se generan en [test_tools.py](../worker/tests/test_tools.py). El archivo Word 97 se construyó con [word97.py](../worker/tests/fixtures/word97.py) y LibreOffice Writer con un perfil temporal. Para repetir la medición consulta [Linux](LINUX.md).

Cada conversión ejecuta el procesador Python. La columna de herramientas identifica los ejecutables adicionales. Las rutas integradas usan pypdf, ReportLab, python-docx, Pillow o las bibliotecas de texto y XML según el formato. Todas admiten elegir carpeta. Los PDF escaneados requieren pdftocairo y Tesseract para extraer texto. La voz MP3 requiere FFmpeg y ffprobe. La transcripción requiere un modelo local de Whisper.

| # | Ruta | Entrada | Salida | Herramientas | Opciones | Prueba | Verificada y MIME |
| ---: | --- | --- | --- | --- | --- | --- | --- |
${rows}

## Qué conserva cada familia

- Las conversiones entre documentos reconstruyen texto. Pueden cambiar el orden, la paginación, los estilos y las tablas, y omitir imágenes o campos. Markdown a HTML conserva formato básico.
- PDF a imagen y TIFF a JPG agrupan las páginas múltiples en un ZIP. TIFF a PDF genera un PDF de imágenes. HEIC utiliza la primera imagen. JPEG y las transcodificaciones con pérdida pueden reducir la calidad.
- La conversión multimedia utiliza la primera pista del tipo solicitado y descarta metadatos. AAC se guarda en un contenedor M4A. Los vídeos generados en la prueba tienen una pista de imagen.
- El reconocimiento de voz y OCR puede cometer errores. Comprueba nombres, números, puntuación e intervalos de los subtítulos antes de utilizarlos.
`;
writeFileSync('docs/CAPABILITIES.md', await format(md, { parser: 'markdown' }));
