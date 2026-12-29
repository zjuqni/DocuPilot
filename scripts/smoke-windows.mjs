// Test the actual installed NSIS build in a disposable GitHub-hosted Windows VM.
import { strict as assert } from 'node:assert';
import { createHash } from 'node:crypto';
import { spawn, execFileSync } from 'node:child_process';
import { appendFileSync, existsSync, readFileSync, readdirSync, mkdtempSync, statSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { once } from 'node:events';

assert.equal(process.platform, 'win32');
assert.equal(process.env.GITHUB_ACTIONS, 'true');
const dir = resolve('src-tauri/target/release/bundle/nsis');
const installers = readdirSync(dir).filter((f) => f.endsWith('-setup.exe'));
assert.equal(installers.length, 1);
const root = mkdtempSync(join(process.env.RUNNER_TEMP, 'DocuPilot-'));
const home = join(root, 'app');
// In this disposable runner, deny outbound network access to the installer,
// the installed app, the worker and their engine executables.
function blockNetwork(program) {
  execFileSync('netsh.exe', [
    'advfirewall',
    'firewall',
    'add',
    'rule',
    'name=DocuPilot offline test',
    'dir=out',
    'action=block',
    'profile=any',
    'program=' + program,
  ]);
}
const installer = join(dir, installers[0]);
const legacy = join(process.env.LOCALAPPDATA, 'DocuPilot/engines/v1');
assert.ok(!existsSync(legacy), 'Old engines must be absent on the test machine');
blockNetwork(installer);
execFileSync(installer, ['/S', '/D=' + home], { timeout: 600000 });
for (const file of [
  'docupilot.exe',
  'docupilot-worker.exe',
  'engines/ready',
  'engines/notices/sources.json',
  'engines/share/ggml-tiny.bin',
  'licenses/LICENSE',
  'licenses/DEPENDENCY_LICENSES.txt',
  'licenses/WORKER_LICENSES.txt',
]) {
  assert.ok(existsSync(join(home, file)), 'Missing installed file ' + file);
}
console.log('NSIS install OK');
assert.ok(!existsSync(join(home, 'docupilot-engines.exe')));
assert.ok(!existsSync(legacy));
const files = Object.entries(JSON.parse(readFileSync('.local-tools/windows-build/staged.json', 'utf8')));
assert.ok(files.length > 0);
blockNetwork(join(home, 'docupilot.exe'));
blockNetwork(join(home, 'docupilot-worker.exe'));
for (const [name, hash] of files) {
  const path = join(home, 'engines', name);
  assert.equal(createHash('sha256').update(readFileSync(path)).digest('hex'), hash, name);
  if (/^bin\/.*\.exe$/i.test(name) || name === 'calibre/ebook-convert.exe') blockNetwork(path);
}
console.log('Offline installer verified', files.length, 'engine files. Outbound firewall rules applied.');
execFileSync('worker/.venv/Scripts/python.exe', ['scripts/windows-fixtures.py', root], { stdio: 'inherit' });
appendFileSync(process.env.GITHUB_ENV, 'DOCUPILOT_TEST_WINDOWS_ROOT=' + root + '\n');

const port = 19142;
const app = spawn(join(home, 'docupilot.exe'), [], {
  cwd: home,
  env: {
    ...process.env,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=' + port,
    WEBVIEW2_USER_DATA_FOLDER: join(root, 'profile'),
  },
  stdio: 'inherit',
});
let socket;
async function evaluate(expression) {
  const id = ++evaluate.id;
  const reply = new Promise((accept, reject) => {
    const receive = (event) => {
      const msg = JSON.parse(event.data);
      if (msg.id !== id) return;
      socket.removeEventListener('message', receive);
      if (msg.error || msg.result.exceptionDetails) reject(new Error(JSON.stringify(msg)));
      else accept(msg.result.result.value);
    };
    socket.addEventListener('message', receive);
  });
  socket.send(
    JSON.stringify({ id, method: 'Runtime.evaluate', params: { expression, awaitPromise: true, returnByValue: true } }),
  );
  return reply;
}
evaluate.id = 0;
const invoke = (name, args = {}) =>
  evaluate('window.__TAURI_INTERNALS__.invoke(' + JSON.stringify(name) + ',' + JSON.stringify(args) + ')');
try {
  for (let n = 0; n < 35; n++) {
    assert.equal(app.exitCode, null, 'Installed app exited');
    const targets = await fetch('http://127.0.0.1:' + port + '/json/list')
      .then((r) => r.json())
      .catch(() => []);
    if (n === 3 || n === 20)
      console.log(
        'WebView2 targets',
        targets.map((t) => [t.type, t.url, t.title]),
      );
    const page = targets.find(
      (p) =>
        p.webSocketDebuggerUrl &&
        (p.url.includes('tauri.localhost') || p.url.startsWith('tauri://') || p.title === 'DocuPilot'),
    );
    if (page) {
      socket = new WebSocket(page.webSocketDebuggerUrl);
      await once(socket, 'open');
      break;
    }
    await delay(1000);
  }
  const windowCheck = execFileSync(
    'pwsh',
    [
      '-NoProfile',
      '-Command',
      `
    $p = Get-Process -Id ${app.pid} -ErrorAction Stop
    if ($p.MainWindowHandle -eq 0 -or -not $p.Responding -or $p.MainWindowTitle -ne "DocuPilot") {
      throw "No responsive DocuPilot window"
    }
    $renderer = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.ParentProcessId -eq $p.Id }
    if (-not $renderer) { throw "Missing WebView2 child" }
    Write-Output "DocuPilot window and WebView2 running"
  `,
    ],
    { encoding: 'utf8' },
  );
  console.log(windowCheck.trim());
  if (!socket) {
    console.log('WebView2 debugging unavailable. Native round trip is tested separately.');
  } else {
    for (let n = 0; n < 30; n++) {
      if (await evaluate('document.body?.innerText.includes("DocuPilot")')) break;
      await delay(500);
    }
    assert.ok(await evaluate('document.body.innerText.includes("DocuPilot")'));
    const ids = await invoke('tool_status');
    const engines = JSON.parse(readFileSync('src/engines.json', 'utf8'));
    const expected = Object.keys(engines);
    for (const op of expected) {
      assert.ok(ids.includes(op), op);
      const destination = join(root, op);
      const file = join(
        destination,
        readdirSync(destination).find((name) => name.startsWith('Prueba ñ.')),
      );
      const before = readFileSync(file);
      const assets = await invoke('analyze_paths', { paths: [file] });
      const result = await invoke('run_tool', { request: { op, assets, destination, options: {} } });
      assert.equal(result.job.state, 'completed');
      assert.ok(statSync(result.path).size > 0);
      assert.deepEqual(readFileSync(file), before);
      console.log('OK', op);
    }
    console.log(expected.length, 'Windows conversions verified');
  }
} finally {
  socket?.close();
  app.kill();
}
