import { createHash } from 'node:crypto';
import {
  closeSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  readSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, extname, join, relative, resolve } from 'node:path';

const root = resolve(process.cwd());
const brandGatePath = resolve(root, 'docs/BRAND_AND_LICENSE_GATE.md');
const brandGate = existsSync(brandGatePath) ? readFileSync(brandGatePath, 'utf8') : '';
const requiredHashLabels = ['source SHA-256', 'known PNG derivative', 'known ICO derivative'];
const documentedHashes = [
  ...brandGate.matchAll(/(source SHA-256|known PNG derivative|known ICO derivative)\s*`([A-F0-9]{64})`/g),
];
const allBrandHashes = [...brandGate.matchAll(/\b[A-F0-9]{64}\b/g)].map((match) => match[0]);
if (
  documentedHashes.length !== requiredHashLabels.length ||
  new Set(documentedHashes.map((match) => match[1])).size !== requiredHashLabels.length ||
  !requiredHashLabels.every((label) => documentedHashes.some((match) => match[1] === label)) ||
  new Set(documentedHashes.map((match) => match[2])).size !== requiredHashLabels.length ||
  allBrandHashes.length !== requiredHashLabels.length ||
  allBrandHashes.some((hash) => !documentedHashes.some((match) => match[2] === hash))
)
  throw new Error('BRAND_GATE_WITHDRAWN_HASHES_MISSING_OR_MALFORMED');

const forbiddenHashes = new Set(documentedHashes.map((match) => match[2]));
const knownDerivativeSizes = new Set([2405, 285478]);
const skippedDirectoryNames = new Set(['.git', 'node_modules']);
const permittedText = new Set(['README.md', 'docs/BRAND_AND_LICENSE_GATE.md']);
const extensionlessTextBasenames = new Set(['.gitignore', '.prettierignore', 'license', 'notice', 'readme']);
const textExtensions = new Set([
  '.bat',
  '.cjs',
  '.cmd',
  '.config',
  '.css',
  '.csv',
  '.cts',
  '.html',
  '.ico',
  '.ini',
  '.js',
  '.json',
  '.jsx',
  '.lock',
  '.map',
  '.md',
  '.mjs',
  '.mts',
  '.properties',
  '.ps1',
  '.py',
  '.pyi',
  '.rs',
  '.sh',
  '.spec',
  '.sql',
  '.svg',
  '.toml',
  '.ts',
  '.tsx',
  '.txt',
  '.xml',
  '.yaml',
  '.yml',
]);
const extraRoots = (process.env.DOCUPILOT_VERIFY_EXTRA_ROOT ?? '')
  .split(';')
  .map((value) => value.trim())
  .filter(Boolean)
  .map((value) => resolve(value));
const forbiddenTextPattern = new RegExp(
  [
    'logo' + 'zjuqni',
    'supplied' + '\\s+(?:pixel[-\\s]*art\\s+)?(?:brand\\s+)?(?:source|graphic|asset|logo)',
    '(?:pixel[-\\s]*art\\s+)?brand\\s+source\\s+(?:is\\s+)?used\\s+as\\s+provided',
    '(?:gr[a\\u00e1]fico|activo|logotipo|logo)\\s+(?:suministrado|proporcionado|provisto)',
    '(?:fuente|origen)\\s+de\\s+marca\\s+(?:pixel(?:[-\\s]*art)?|en\\s+p\\u00edxeles)\\s+(?:suministrad[oa]|proporcionad[oa]|provist[oa])',
  ].join('|'),
  'i',
);
const isPermittedTextPath = (rel) => permittedText.has(rel);
const textIsForbidden = (text) =>
  forbiddenTextPattern.test(text) || [...forbiddenHashes].some((hash) => text.toUpperCase().includes(hash));
const isUnderExtraRoot = (path) => extraRoots.some((extra) => path.startsWith(extra));
const isReleaseArtifact = (rel, path) =>
  (isUnderExtraRoot(path) && /\.(?:exe|dll|msi)$/i.test(path)) ||
  /^src-tauri\/target\/.*(?:release|bundle|resources).*\.(?:exe|dll|msi)$/i.test(rel);
const shouldInspectText = (rel, path) => {
  if (textExtensions.has(extname(rel).toLowerCase())) return true;
  if (!rel.includes('/') && extensionlessTextBasenames.has(basename(rel).toLowerCase())) return true;
  if (extname(rel).toLowerCase() === '.exe' && isUnderExtraRoot(path)) return true;
  return /^(?:dist\/|src-tauri\/target\/.*(?:release|bundle|resources).*\.(?:exe|dll|msi))$/i.test(rel);
};
const hasForbiddenText = (path, size) => {
  const descriptor = openSync(path, 'r');
  const buffer = Buffer.allocUnsafe(64 * 1024);
  let tail = '';
  try {
    for (let position = 0; position < size; position += buffer.length) {
      const length = readSync(descriptor, buffer, 0, buffer.length, position);
      const text = tail + buffer.subarray(0, length).toString('latin1');
      if (textIsForbidden(text)) return true;
      tail = text.slice(-64);
    }
    return false;
  } finally {
    closeSync(descriptor);
  }
};
const scan = (path, failures, base = root) => {
  if (!existsSync(path)) return;
  const stat = statSync(path);
  if (stat.isDirectory()) {
    if (skippedDirectoryNames.has(basename(path))) return;
    for (const entry of readdirSync(path)) scan(join(path, entry), failures, base);
    return;
  }
  const rel = relative(base, path).replaceAll('\\', '/');
  if (forbiddenTextPattern.test(rel)) failures.push(`forbidden name: ${rel}`);
  const hashCandidate =
    (base === root && rel.startsWith('src/assets/')) ||
    knownDerivativeSizes.has(stat.size) ||
    isReleaseArtifact(rel, path);
  if (hashCandidate) {
    const digest = createHash('sha256').update(readFileSync(path)).digest('hex').toUpperCase();
    if (forbiddenHashes.has(digest)) failures.push(`forbidden hash: ${rel}`);
  }
  if (!isPermittedTextPath(rel) && shouldInspectText(rel, path) && hasForbiddenText(path, stat.size))
    failures.push(`forbidden reference: ${rel}`);
};
const runSelfTest = () => {
  const tempPrefix = join(tmpdir(), 'docupilot-withdrawn-selftest-');
  const fixtureRoot = mkdtempSync(tempPrefix);
  if (!fixtureRoot.startsWith(tempPrefix)) throw new Error('SELF_TEST_TEMP_ROOT_INVALID');
  try {
    mkdirSync(join(fixtureRoot, 'worker'));
    mkdirSync(join(fixtureRoot, 'tests'));
    mkdirSync(join(fixtureRoot, 'docs'));
    const staleNotice = ['supplied', 'pixel-art', 'brand', 'source', 'is', 'used', 'as', 'provided'].join(' ');
    const hashReference = `reference ${[...forbiddenHashes][0]}`;
    writeFileSync(join(fixtureRoot, 'NOTICE'), staleNotice);
    writeFileSync(join(fixtureRoot, 'worker', 'x.py'), hashReference);
    writeFileSync(join(fixtureRoot, 'tests', 'x.ts'), hashReference);
    writeFileSync(join(fixtureRoot, 'README.md'), hashReference);
    writeFileSync(join(fixtureRoot, 'docs', 'BRAND_AND_LICENSE_GATE.md'), hashReference);
    const failures = [];
    scan(fixtureRoot, failures, fixtureRoot);
    for (const expected of ['NOTICE', 'worker/x.py', 'tests/x.ts'])
      if (!failures.some((failure) => failure.endsWith(expected)))
        throw new Error(`SELF_TEST_NOT_REJECTED:${expected}`);
    for (const allowed of ['README.md', 'docs/BRAND_AND_LICENSE_GATE.md'])
      if (failures.some((failure) => failure.endsWith(allowed)))
        throw new Error(`SELF_TEST_ALLOWED_REJECTED:${allowed}`);
  } finally {
    if (fixtureRoot.startsWith(tempPrefix)) rmSync(fixtureRoot, { recursive: true, force: true });
  }
  console.log('withdrawn-logo verifier self-test: clean');
};

if (process.argv.includes('--self-test')) {
  runSelfTest();
  process.exit(0);
}
const failures = [];
scan(root, failures);
for (const extraRoot of extraRoots) scan(extraRoot, failures);
if (failures.length) throw new Error(`WITHDRAWN_LOGO_FOUND\n${failures.join('\n')}`);
console.log('withdrawn-logo verification: clean');
