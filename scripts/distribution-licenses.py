"""Collect installed license texts for the desktop package, without network access."""

import json
from pathlib import Path
import subprocess
import sys
import sysconfig

ROOT = Path(__file__).resolve().parents[1]
DATA = json.loads((ROOT / "docs/LICENSE_INVENTORY.json").read_text())
BUNDLED = {(p["ecosystem"], p["name"], p["version"]) for p in DATA["entries"] if p["bundled"]}
texts = {}


def include(component, path):
    text = path.read_text(encoding="utf-8").strip()
    if not text:
        raise RuntimeError(f"Empty license for {component}")
    texts.setdefault(text, set()).add(component)


def collect(component, folder):
    matches = [
        p for p in sorted(folder.iterdir())
        if p.is_file() and p.name.lower().startswith(("licen", "copying", "notice", "unlicense"))
    ]
    if not matches:
        raise RuntimeError(f"Missing license for {component}")
    for path in matches:
        include(component, path)


packages = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--offline", "--format-version=1",
    "--filter-platform", "x86_64-pc-windows-msvc" if sys.platform == "win32" else "x86_64-unknown-linux-gnu",
    "--manifest-path", str(ROOT / "src-tauri/Cargo.toml"),
]))["packages"]
crates = {p["name"]: Path(p["manifest_path"]).parent for p in packages}
for p in packages:
    name = p["name"]
    if name == "docupilot" or ("cargo", name, p["version"]) not in BUNDLED:
        continue
    label = f"cargo {name} {p['version']}  https://crates.io/crates/{name}/{p['version']}"
    if name in ("dlopen2", "dlopen2_derive"):
        # Both crates are built from OpenByteDev/dlopen2, commit cc80e4a0.
        include(label, ROOT / "packaging/licenses/dlopen2.txt")
    elif name in ("webview2-com", "webview2-com-macros", "webview2-com-sys"):
        # wravery/webview2-rs, commit b74dc5e2.
        include(label, ROOT / "packaging/licenses/webview2-rs.txt")
    elif name == "alloc-stdlib":
        include(label, crates["alloc-no-stdlib"] / "LICENSE")
    elif name == "selectors":
        include(label, ROOT / "packaging/licenses/MPL-2.0.txt")
    elif name.startswith("unic-") or name in ("libappindicator-sys", "tauri-plugin"):
        if "Apache-2.0" not in p["license"]:
            raise RuntimeError(f"Review the license of {name}")
        include(label, ROOT / "LICENSE")
    else:
        collect(label, Path(p["manifest_path"]).parent)

store = ROOT / "node_modules/.pnpm"
for ecosystem, name, version in sorted(BUNDLED):
    if ecosystem != "npm":
        continue
    manifests = sorted(store.glob(f"*/node_modules/{name}/package.json"))
    folder = next(p.parent for p in manifests if json.loads(p.read_text(encoding="utf-8"))["version"] == version)
    collect(f"npm {name} {version}", folder)

license_root = Path(sys.base_prefix) if sys.platform == "win32" else Path(sysconfig.get_path("stdlib"))
include("CPython " + sys.version.split()[0], license_root / "LICENSE.txt")
include("PyInstaller bootloader", next(Path(sysconfig.get_path("purelib")).glob("pyinstaller-*.dist-info/licenses/COPYING.txt")))
out = ROOT / "src-tauri/binaries/DEPENDENCY_LICENSES.txt"
out.parent.mkdir(parents=True, exist_ok=True)
with out.open("w", encoding="utf-8") as f:
    for text, names in texts.items():
        print("\n".join(sorted(names)), text, sep="\n\n", end="\n\n", file=f)
print(f"Collected {len(texts)} distinct license texts")
