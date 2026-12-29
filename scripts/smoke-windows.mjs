// Test the actual installed NSIS build in a disposable GitHub-hosted Windows VM.
import { strict as assert } from 'node:assert';
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, mkdtempSync, statSync } from 'node:fs';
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
execFileSync(join(dir, installers[0]), ['/S', '/D=' + home], { timeout: 180000 });
for (const file of [
  'docupilot.exe',
  'docupilot-worker.exe',
  'licenses/LICENSE',
  'licenses/DEPENDENCY_LICENSES.txt',
  'licenses/WORKER_LICENSES.txt',
]) {
  assert.ok(existsSync(join(home, file)), 'Missing installed file ' + file);
}
console.log('NSIS install OK');
execFileSync(
  'worker/.venv/Scripts/python.exe',
  [
    '-c',
    `
from pathlib import Path
import sys, runpy
tools = runpy.run_path("worker/tests/test_tools.py")
for op, cap in tools["ROUTES"].items():
    if tools["ENGINES"][op]: continue
    dest = Path(sys.argv[1]) / op
    dest.mkdir()
    tools["fixture"](dest / ("Prueba ñ." + cap["inputFormats"][0]))
`,
    root,
  ],
  { stdio: 'inherit' },
);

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
  for (let n = 0; n < 90; n++) {
    assert.equal(app.exitCode, null, 'Installed app exited');
    const targets = await fetch('http://127.0.0.1:' + port + '/json/list')
      .then((r) => r.json())
      .catch(() => []);
    const page = targets.find((p) => p.type === 'page' && /^https?:\/\/tauri\.localhost\//.test(p.url));
    if (page) {
      socket = new WebSocket(page.webSocketDebuggerUrl);
      await once(socket, 'open');
      break;
    }
    await delay(1000);
  }
  assert.ok(socket, 'WebView2 did not start');
  for (let n = 0; n < 30; n++) {
    if (await evaluate('document.body?.innerText.includes("DocuPilot")')) break;
    await delay(500);
  }
  assert.ok(await evaluate('document.body.innerText.includes("DocuPilot")'));
  const ids = await invoke('tool_status');
  const engines = JSON.parse(readFileSync('src/engines.json', 'utf8'));
  const expected = Object.keys(engines).filter((op) => !engines[op].length);
  for (const op of expected) {
    assert.ok(ids.includes(op), op);
    const destination = join(root, op);
    const file = join(destination, readdirSync(destination)[0]);
    const before = readFileSync(file);
    const assets = await invoke('analyze_paths', { paths: [file] });
    const result = await invoke('run_tool', { request: { op, assets, destination, options: {} } });
    assert.equal(result.job.state, 'completed');
    assert.ok(statSync(result.path).size > 0);
    assert.deepEqual(readFileSync(file), before);
    console.log('OK', op);
  }
  console.log(expected.length, 'built-in Windows conversions verified');
} finally {
  socket?.close();
  app.kill();
}
