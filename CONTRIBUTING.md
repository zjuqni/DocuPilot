# Contribuir a DocuPilot

Gracias por ayudar a mejorar DocuPilot. Puedes abrir un [issue](https://github.com/zjuqni/DocuPilot/issues/new/choose) en español o inglés. Para informar de una vulnerabilidad usa el [canal privado](SECURITY.md).

## Trabajar en Windows

Consulta los [requisitos de Windows y la compilación del instalador](docs/WINDOWS.md). El [flujo de Windows](.github/workflows/windows.yml) verifica el procesador y prueba la instalación en un equipo temporal de GitHub Actions.

## Trabajar en Linux

1. Instala los [requisitos del entorno](docs/DEPENDENCIES.md) y clona tu fork. Crea una rama para el cambio.
2. Ejecuta estos comandos en la raíz. El procesador se construye antes de compilar la aplicación nativa.

```bash
pnpm install --frozen-lockfile
pnpm worker:build
pnpm tauri dev
```

3. Acompaña el cambio con una prueba. Usa documentos inventados y elimina los metadatos personales. Para los controles visibles incluye los textos en español e inglés.
4. Antes de enviar la propuesta, ejecuta las siguientes comprobaciones.

```bash
pnpm lint
pnpm format:check
pnpm build
pnpm test run
pnpm licenses:check
pnpm brand:verify
(cd worker && uv run --frozen pytest -q -rs)
(cd src-tauri && cargo fmt --check && cargo test --locked)
```

Los motores opcionales ausentes pueden omitir pruebas. Indica la distribución y las comprobaciones ejecutadas en tu propuesta. El [recorrido de escritorio](docs/LINUX.md) usa una sesión gráfica con datos temporales. Modifica los inventarios mediante `pnpm licenses:generate` si cambian las dependencias.

## Qué revisar

- **Privacidad.** Mantén el procesamiento local. Evita enviar rutas, nombres o contenido a servicios externos.
- **Integridad.** Prueba colisiones, interrupciones y cancelación si cambias cómo se escriben o mueven los archivos.
- **Accesibilidad.** Comprueba que se pueda usar el teclado y que los controles tengan etiquetas.
- **Distribución.** Usa `./scripts/build-linux.sh` para generar una compilación local. En Arch, la carpeta `release/` contiene el paquete para compartir y sus sumas de verificación. Deja los binarios fuera de Git.

Al enviar código confirmas que puedes distribuirlo bajo la [licencia del proyecto](LICENSE).
