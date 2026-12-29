import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';

const root = process.cwd();
const source = resolve(root, 'src/assets/app-icon.svg');
const destination = resolve(root, 'src-tauri/icons');
const tempPrefix = join(tmpdir(), 'docupilot-icon-');
const temp = mkdtempSync(tempPrefix);
const retained = ['32x32.png', '128x128.png', '128x128@2x.png', 'icon.ico'];
const hash = (path) => createHash('sha256').update(readFileSync(path)).digest('hex');

try {
  if (!existsSync(source)) throw new Error('APP_ICON_SOURCE_MISSING');
  const cli = resolve(root, 'node_modules/@tauri-apps/cli/tauri.js');
  if (!existsSync(cli)) throw new Error('LOCKFILE_PINNED_TAURI_CLI_MISSING');
  execFileSync(process.execPath, [cli, 'icon', source, '--output', temp], { cwd: root, stdio: 'inherit' });
  mkdirSync(destination, { recursive: true });
  for (const file of retained) {
    const generated = join(temp, file);
    if (!existsSync(generated)) throw new Error(`TAURI_ICON_OUTPUT_MISSING:${file}`);
    copyFileSync(generated, join(destination, file));
  }
  console.log(JSON.stringify(Object.fromEntries(retained.map((file) => [file, hash(join(destination, file))]))));
} finally {
  if (basename(temp).startsWith('docupilot-icon-') && temp.startsWith(tempPrefix))
    rmSync(temp, { recursive: true, force: true });
}
