import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { resolve } from 'node:path';

const root = process.cwd();
const worker = resolve(root, 'worker');
const binaries = resolve(root, 'src-tauri', 'binaries');
const work = resolve(root, 'worker', '.pyinstaller-work');
const target = { win32: 'x86_64-pc-windows-msvc', linux: 'x86_64-unknown-linux-gnu' }[process.platform];
if (process.arch !== 'x64' || !target) throw new Error('WORKER_BUILD_REQUIRES_LINUX_OR_WINDOWS_X64');
mkdirSync(binaries, { recursive: true });
rmSync(work, { recursive: true, force: true });
execFileSync(
  'uv',
  [
    'run',
    '--frozen',
    '--project',
    worker,
    'pyinstaller',
    '--noconfirm',
    '--clean',
    '--onefile',
    '--console',
    '--paths',
    worker,
    '--name',
    `docupilot-worker-${target}`,
    '--distpath',
    binaries,
    '--workpath',
    work,
    '--specpath',
    work,
    resolve(worker, 'docupilot_worker', 'protocol.py'),
  ],
  { cwd: root, stdio: 'inherit' },
);

if (process.platform === 'win32') {
  execFileSync(
    'uv',
    [
      'run',
      '--frozen',
      '--project',
      worker,
      'pyinstaller',
      '--noconfirm',
      '--clean',
      '--onefile',
      '--console',
      '--name',
      'docupilot-engines',
      '--distpath',
      binaries,
      '--workpath',
      work,
      '--specpath',
      work,
      '--add-data',
      resolve(root, 'packaging/windows/packages.json') + ';.',
      resolve(root, 'packaging/windows/engines.py'),
    ],
    { cwd: root, stdio: 'inherit' },
  );
}
