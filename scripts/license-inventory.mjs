import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, resolve } from 'node:path';

const root = process.cwd();
const inventoryPath = resolve(root, 'docs/LICENSE_INVENTORY.json');
const noticesPath = resolve(root, 'THIRD_PARTY_NOTICES.md');
const sourceOfferPath = resolve(root, 'SOURCE_OFFER.md');
const require = createRequire(import.meta.url);
const WINDOWS_TARGET = 'x86_64-pc-windows-msvc';
const CARGO_TOOLCHAIN = process.env.DOCUPILOT_CARGO_TOOLCHAIN ?? 'stable';
const LINUX_TARGET = 'x86_64-unknown-linux-gnu';
const POLICY_VERSION = '2026-08-09.1';
const readText = (path) => readFileSync(path, 'utf8');
const readJson = (path) => JSON.parse(readText(path));
const canonical = (value) => `${JSON.stringify(value, null, 2)}\n`;
const normalizedPath = (value) => value.replace(/\\/g, '/');
const normalizeUrl = (value, fallback) => {
  const url = typeof value === 'string' ? value : value?.url;
  return (url ?? fallback).replace(/^git\+/, '').replace(/\.git$/, '');
};
const licenseStatus = (license) => {
  if (!license || license === 'UNKNOWN') return 'blocked-unknown-license';
  const normalized = license.replace(/[()]/g, '').replace(/\s*\/\s*/g, ' OR ');
  const alternatives = normalized.split(/\s+OR\s+/i);
  const allowed =
    /^(?:Apache-2\.0|MIT|ISC|BSD-[0-4]-Clause|0BSD|Zlib|Unlicense|CC0-1\.0|BSL-1\.0|Unicode-DFS-2016|Unicode-3\.0|MPL-2\.0|PSF-2\.0)(?:\s+WITH\s+[A-Za-z0-9.-]+)?(?:\s+AND\s+(?:Apache-2\.0|MIT|ISC|BSD-[0-4]-Clause|0BSD|Zlib|Unlicense|CC0-1\.0|BSL-1\.0|Unicode-DFS-2016|Unicode-3\.0|MPL-2\.0|PSF-2\.0))*$/;
  if (alternatives.some((part) => allowed.test(part.trim()))) return 'eligible';
  if (/(?:^|[-\s])(A?GPL|SSPL)-|AGPL|Commercial|Proprietary/i.test(normalized)) return 'blocked-prohibited-license';
  return 'blocked-unapproved-license-expression';
};
const assertGate = (entries) => {
  const blocked = entries.filter((entry) => entry.bundled && entry.eligibility !== 'eligible');
  if (blocked.length)
    throw new Error(
      `LICENSE_RELEASE_GATE_BLOCKED:${blocked.map((entry) => `${entry.ecosystem}:${entry.name}@${entry.version}`).join(',')}`,
    );
};

function installedManifest(name, from = root) {
  const virtualManifest = (candidate) => {
    const manifest = readJson(candidate);
    const store = resolve(root, 'node_modules/.pnpm');
    if (!existsSync(store)) return { manifestPath: candidate, manifest };
    const found = readdirSync(store)
      .sort()
      .map((folder) => resolve(store, folder, 'node_modules', name, 'package.json'))
      .find((path) => existsSync(path) && readJson(path).version === manifest.version);
    return found ? { manifestPath: found, manifest: readJson(found) } : { manifestPath: candidate, manifest };
  };
  const direct = resolve(from, 'node_modules', name, 'package.json');
  if (existsSync(direct)) return virtualManifest(direct);
  const physicalFrom = existsSync(from) ? realpathSync(from) : from;
  const physical = resolve(physicalFrom, 'node_modules', name, 'package.json');
  if (existsSync(physical)) return virtualManifest(physical);
  try {
    const manifestPath = require.resolve(`${name}/package.json`, { paths: [from] });
    return virtualManifest(manifestPath);
  } catch {
    return null;
  }
}

function npmClosure() {
  const manifest = readJson(resolve(root, 'package.json'));
  const queue = Object.keys(manifest.dependencies ?? {}).map((name) => ({ name, from: root }));
  const seen = new Set();
  const entries = [];
  while (queue.length) {
    const current = queue.shift();
    const loaded = installedManifest(current.name, current.from);
    if (!loaded) throw new Error(`NPM_RUNTIME_PACKAGE_UNRESOLVED:${current.name}`);
    const key = `${loaded.manifest.name}@${loaded.manifest.version}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const license = loaded.manifest.license ?? 'UNKNOWN';
    entries.push({
      ecosystem: 'npm',
      name: loaded.manifest.name,
      version: loaded.manifest.version,
      license,
      sourceUrl: normalizeUrl(
        loaded.manifest.repository ?? loaded.manifest.homepage,
        `https://registry.npmjs.org/${loaded.manifest.name}`,
      ),
      integration:
        current.from === root ? 'pnpm production direct dependency' : 'pnpm production transitive dependency',
      bundled: true,
      eligibility: licenseStatus(license),
      evidence: 'installed pnpm production dependency closure; pnpm-lock importer dependencies',
    });
    for (const dependency of new Set([
      ...Object.keys(loaded.manifest.dependencies ?? {}),
      ...Object.keys(loaded.manifest.optionalDependencies ?? {}),
    ]))
      queue.push({ name: dependency, from: dirname(loaded.manifestPath) });
  }
  return {
    entries,
    omittedDevDirect: Object.entries(manifest.devDependencies ?? {})
      .map(([name, specifier]) => `${name}@${specifier}`)
      .sort(codePointCompare),
  };
}

function cargoClosure(target) {
  const metadata = JSON.parse(
    execFileSync(
      'cargo',
      [
        `+${CARGO_TOOLCHAIN}`,
        'metadata',
        '--manifest-path',
        'src-tauri/Cargo.toml',
        '--locked',
        '--filter-platform',
        target,
        '--format-version',
        '1',
      ],
      { cwd: root, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 },
    ),
  );
  const rootManifest = normalizedPath(resolve(root, 'src-tauri/Cargo.toml'));
  const rootPackage = metadata.packages.find(
    (pkg) => pkg.name === 'docupilot' && normalizedPath(pkg.manifest_path) === rootManifest,
  );
  if (!rootPackage || !metadata.resolve) throw new Error('CARGO_METADATA_ROOT_UNRESOLVED');
  const packages = new Map(metadata.packages.map((pkg) => [pkg.id, pkg]));
  const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
  const seen = new Set([rootPackage.id]);
  const queue = [rootPackage.id];
  while (queue.length) {
    const node = nodes.get(queue.shift());
    if (!node) throw new Error('CARGO_METADATA_NODE_UNRESOLVED');
    for (const dependency of node.deps) {
      if (!dependency.dep_kinds.some((kind) => kind.kind !== 'dev') || seen.has(dependency.pkg)) continue;
      seen.add(dependency.pkg);
      queue.push(dependency.pkg);
    }
  }
  return [...seen].map((id) => {
    const pkg = packages.get(id);
    if (!pkg) throw new Error('CARGO_METADATA_PACKAGE_UNRESOLVED');
    const license = pkg.license ?? 'UNKNOWN';
    return {
      ecosystem: 'cargo',
      name: pkg.name,
      version: pkg.version,
      license,
      sourceUrl: normalizeUrl(
        pkg.repository,
        pkg.source?.startsWith('registry+')
          ? `https://crates.io/crates/${pkg.name}`
          : 'https://github.com/zjuqni/DocuPilot',
      ),
      integration:
        pkg.id === rootPackage.id ? 'DocuPilot release root' : 'Cargo metadata runtime/build transitive dependency',
      bundled: true,
      eligibility: licenseStatus(license),
      evidence: `cargo metadata --locked --filter-platform ${target}; dev dependency edges excluded`,
    };
  });
}

function pythonEntries() {
  const project = readText(resolve(root, 'worker/pyproject.toml'));
  const lock = readText(resolve(root, 'worker/uv.lock'));
  const projectSection = project.match(/\[project\]([\s\S]*?)(?:\n\[|$)/)?.[1];
  const dependencyList = projectSection?.match(/^dependencies\s*=\s*\[([\s\S]*?)\]/m)?.[1] ?? '';
  if (!dependencyList.includes('python-docx==1.2.0')) throw new Error('PYTHON_RUNTIME_DEPENDENCY_CONTRACT_INVALID');
  const packages = lock
    .split(/^\[\[package\]\]\s*$/m)
    .slice(1)
    .map((block) => ({
      name: block.match(/^\s*name\s*=\s*"([^"]+)"/m)?.[1],
      version: block.match(/^\s*version\s*=\s*"([^"]+)"/m)?.[1],
    }))
    .filter((pkg) => pkg.name && pkg.version);
  if (packages.some((pkg) => pkg.name.toLowerCase() === 'pymupdf') || /\bpymupdf\b/i.test(project))
    throw new Error('PYMUPDF_BUNDLED_RELEASE_STOP');
  const worker = packages.find((pkg) => pkg.name === 'docupilot-worker');
  if (!worker) throw new Error('PYTHON_WORKER_LOCK_ROOT_MISSING');
  const packageMap = new Map(packages.map((pkg) => [pkg.name, pkg]));
  const runtimeNames = [
    'docupilot-worker',
    'python-docx',
    'lxml',
    'typing-extensions',
    'reportlab',
    'charset-normalizer',
    'pypdf',
    'mistune',
    'striprtf',
    'pillow',
    'defusedxml',
  ];
  if (runtimeNames.some((name) => !packageMap.has(name))) throw new Error('PYTHON_RUNTIME_LOCK_INCOMPLETE');
  const runtimeLicenses = {
    'docupilot-worker': 'Apache-2.0',
    'python-docx': 'MIT',
    lxml: 'BSD-3-Clause',
    'typing-extensions': 'PSF-2.0',
    reportlab: 'BSD-3-Clause',
    'charset-normalizer': 'MIT',
    pypdf: 'BSD-3-Clause',
    mistune: 'BSD-3-Clause',
    striprtf: 'BSD-3-Clause',
    pillow: 'MIT-CMU',
    defusedxml: 'PSF-2.0',
  };
  const devPackages = packages
    .filter((pkg) => !runtimeNames.includes(pkg.name))
    .sort((a, b) => codePointCompare(`${a.name}\0${a.version}`, `${b.name}\0${b.version}`));
  return [
    ...runtimeNames.map((name) => {
      const pkg = packageMap.get(name);
      return {
        ecosystem: 'python',
        name: pkg.name,
        version: pkg.version,
        license: runtimeLicenses[name],
        sourceUrl:
          name === 'docupilot-worker'
            ? 'https://github.com/zjuqni/DocuPilot'
            : `https://pypi.org/project/${name}/${pkg.version}/`,
        integration:
          name === 'docupilot-worker'
            ? 'PyInstaller bundled document-worker sidecar root'
            : 'Document worker runtime dependency',
        bundled: true,
        eligibility: 'eligible',
        evidence: 'worker/pyproject.toml runtime dependency; uv.lock closure; PyInstaller sidecar build',
      };
    }),
    {
      ecosystem: 'python-build',
      name: 'PyInstaller bootloader',
      version: packageMap.get('pyinstaller')?.version ?? 'missing',
      license: 'GPL-2.0-or-later WITH bootloader-exception',
      sourceUrl: 'https://pyinstaller.org/',
      integration: 'bundled sidecar bootloader exception',
      bundled: true,
      eligibility: 'eligible',
      evidence:
        'PyInstaller bootloader exception permits distribution of the generated sidecar; build dependency pinned in worker/uv.lock',
    },
    ...devPackages.map((pkg) => ({
      ecosystem: 'python-dev',
      name: pkg.name,
      version: pkg.version,
      license: 'UNKNOWN',
      sourceUrl: 'https://pypi.org/',
      integration:
        'uv build/test closure; PyInstaller package code is not bundled (bootloader exception recorded separately)',
      bundled: false,
      eligibility: 'not-bundled-dev-only',
      evidence: 'worker/uv.lock development/build dependency closure',
    })),
    {
      ecosystem: 'python',
      name: 'PyMuPDF',
      version: 'not-installed',
      license: 'AGPL-3.0-or-commercial',
      sourceUrl: 'https://pymupdf.readthedocs.io/',
      integration: 'hard release-stop guard',
      bundled: false,
      eligibility: 'blocked-not-bundled-guard',
      evidence: 'absent from worker/pyproject.toml and worker/uv.lock; bundled entry fails the gate',
    },
  ];
}

function staticEntries(omittedDevDirect) {
  return [
    {
      ecosystem: 'app',
      name: 'DocuPilot application and source',
      version: readJson(resolve(root, 'package.json')).version,
      license: 'Apache-2.0',
      sourceUrl: 'https://github.com/zjuqni/DocuPilot',
      integration: 'application source and release',
      bundled: true,
      eligibility: 'eligible',
      evidence: 'package and Cargo manifests declare Apache-2.0',
    },
    {
      ecosystem: 'external-tool',
      name: 'Linux system converters',
      version: 'user-installed',
      license: 'VARIES',
      sourceUrl: 'local installation only',
      integration: 'locally installed command line tools',
      bundled: false,
      eligibility: 'not-bundled-external',
      evidence: 'Linux converters are installed separately',
    },
    {
      ecosystem: 'npm-dev',
      name: 'pnpm direct development dependencies',
      version: 'lock-only',
      license: 'UNKNOWN',
      sourceUrl: 'pnpm-lock.yaml',
      integration: 'development-only; omitted from production distribution',
      bundled: false,
      eligibility: 'not-bundled-dev-only',
      evidence: `package.json devDependencies omitted: ${omittedDevDirect.join(', ')}`,
    },
  ];
}

function notices(entries) {
  const bundled = entries.filter((entry) => entry.bundled).sort(sortEntries);
  const rows = [
    ['Ecosystem', 'Component', 'Version', 'License', 'Source'],
    ...bundled.map((entry) => [entry.ecosystem, entry.name, entry.version, entry.license, entry.sourceUrl]),
  ];
  const widths = rows[0].map((_, column) => Math.max(...rows.map((row) => row[column].length)));
  const line = (row) => `| ${row.map((value, column) => value.padEnd(widths[column])).join(' | ')} |`;
  const separator = `| ${widths.map((width) => '-'.repeat(width)).join(' | ')} |`;
  const table = [line(rows[0]), separator, ...rows.slice(1).map(line)].join('\n');
  return `# Third-party notices\n\nDocuPilot application and source are Apache-2.0. This deterministic notice file is generated from \`docs/LICENSE_INVENTORY.json\`; edit inputs and run \`pnpm licenses:generate\`, not this file.\n\n## Bundled distribution closure\n\n${table}\n\n## Included notices and boundaries\n\n- DocuPilot application/source: Apache-2.0.\n- App-owned package glyph: generated from \`src/assets/app-icon.svg\`; it has no third-party attribution requirement.\n- Linux converters are installed separately. The Windows offline installer includes independent command-line programs and speech data under their own licenses. See engines/notices/README.md, engines/notices/sources.json and engines/share/licenses.\n- PyMuPDF is absent. Any bundled PyMuPDF requires commercial licensing or complete AGPL corresponding-source/build/notices/source-offer compliance and a boundary review; otherwise the release gate fails.\n`;
}
function sourceOffer() {
  return `# Corresponding-source and worker boundary notice\n\nDocuPilot source is provided under Apache-2.0 in this repository. The current release closure contains no AGPL component. The standalone Python worker communicates only through private stdin JSON descriptors and stdout JSON Lines.\n\nPyMuPDF is absent and is a hard release stop: any future bundled PyMuPDF release requires either a recorded commercial license or complete AGPL corresponding-source, build, notice, and source-offer compliance plus a boundary review. On Linux, converters are installed separately. The Windows distribution aggregates independent programs, run as separate processes. See [Windows component sources](packaging/windows/README.md) and the matching [release downloads](https://github.com/zjuqni/DocuPilot/releases/tag/v1.2.0) for corresponding sources, build recipes, patches and notices. The Windows engine manifest is separate from the application dependency closure.\n`;
}
const codePointCompare = (left, right) => (left < right ? -1 : left > right ? 1 : 0);
const sortEntries = (a, b) =>
  codePointCompare([a.ecosystem, a.name, a.version].join('\0'), [b.ecosystem, b.name, b.version].join('\0'));

const npm = npmClosure();
const cargo = new Map();
for (const target of [WINDOWS_TARGET, LINUX_TARGET])
  for (const entry of cargoClosure(target)) {
    const key = entry.name + '@' + entry.version;
    const prior = cargo.get(key);
    if (prior) prior.evidence += ' / ' + target;
    else cargo.set(key, entry);
  }
const entries = [...npm.entries, ...cargo.values(), ...pythonEntries(), ...staticEntries(npm.omittedDevDirect)].sort(
  sortEntries,
);
assertGate(entries);
// Standalone Windows programs retain their own licenses and source notices.
const windowsPackages = readJson(resolve(root, 'packaging/windows/packages.json'));
const windowsSources = readJson(resolve(root, 'packaging/windows/sources.json'));
if (canonical(Object.keys(windowsPackages).sort()) !== canonical(Object.keys(windowsSources).sort()))
  throw new Error('WINDOWS_SOURCES_INCOMPLETE');
for (const [name, sha] of Object.entries(windowsPackages)) {
  const { license, source } = windowsSources[name];
  if (
    !/^[a-f0-9]{64}$/.test(sha) ||
    !license ||
    /AGPL|UNKNOWN|proprietary/i.test(license) ||
    !source.startsWith('https://repo.msys2.org/mingw/sources/')
  )
    throw new Error('WINDOWS_ENGINE_REVIEW_REQUIRED:' + name);
}
const inventory = {
  version: 2,
  policyVersion: POLICY_VERSION,
  generatedFrom: [
    'pnpm-lock.yaml + installed pnpm production closure',
    `cargo metadata --locked --filter-platform ${WINDOWS_TARGET}`,
    `cargo metadata --locked --filter-platform ${LINUX_TARGET}`,
    'worker/pyproject.toml + worker/uv.lock',
  ],
  entries,
};
const expected = canonical(inventory);
const expectedNotices = notices(entries);
const expectedOffer = sourceOffer();
if (process.argv.includes('--write')) {
  writeFileSync(inventoryPath, expected);
  writeFileSync(noticesPath, expectedNotices);
  writeFileSync(sourceOfferPath, expectedOffer);
}
if (!existsSync(inventoryPath) || readText(inventoryPath) !== expected)
  throw new Error('LICENSE_INVENTORY_STALE_RUN_PNPM_LICENSES_GENERATE');
if (!existsSync(noticesPath) || readText(noticesPath) !== expectedNotices)
  throw new Error('THIRD_PARTY_NOTICES_STALE_RUN_PNPM_LICENSES_GENERATE');
if (!existsSync(sourceOfferPath) || readText(sourceOfferPath) !== expectedOffer)
  throw new Error('SOURCE_OFFER_STALE_RUN_PNPM_LICENSES_GENERATE');
console.log(
  `license gate: bundled=${entries.filter((entry) => entry.bundled).length}; npm=${npm.entries.length}; cargo=${entries.filter((entry) => entry.ecosystem === 'cargo').length}; python-runtime=${entries.filter((entry) => entry.ecosystem === 'python').length}; python-dev=${entries.filter((entry) => entry.ecosystem === 'python-dev').length}`,
);
