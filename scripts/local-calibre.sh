#!/usr/bin/env bash
# Optional development helper. Use the installed Calibre if it is available.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -x /usr/bin/ebook-convert ]]; then
  /usr/bin/ebook-convert --version
  exit 0
fi
mkdir -p .local-tools/calibre .local-tools/runtime/usr/bin
packages=$(pacman -Sp --print-format '%n %l %h' calibre)
while read -r name url hash; do
  case "$name" in
    # Not used by the plain EPUB export.
    python-pygments|python-texttable) continue ;;
  esac
  file=".local-tools/calibre/$name.pkg"
  if ! echo "$hash  $file" | sha256sum --check - >/dev/null 2>&1; then
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 --max-time 300 -o "$file" "$url"
  fi
  echo "$hash  $file" | sha256sum --check -
  bsdtar -xf "$file" -C .local-tools/calibre usr/
done <<< "$packages"
launcher=.local-tools/runtime/usr/bin/ebook-convert
cat >"$launcher" <<'LAUNCHER'
#!/usr/bin/env bash
set -eu
prefix=$(realpath "$(dirname "$0")/../../../calibre/usr")
export CALIBRE_PYTHON_PATH="$prefix/lib/calibre"
export CALIBRE_RESOURCES_PATH="$prefix/share/calibre"
export CALIBRE_EXTENSIONS_PATH="$prefix/lib/calibre/calibre/plugins"
export CALIBRE_EXECUTABLES_PATH="$prefix/bin"
version=$(/usr/bin/python3 -I -c 'import sys;print("%s.%s" % sys.version_info[:2])')
export PYTHONPATH="$prefix/lib/python$version/site-packages"
export LD_LIBRARY_PATH="$prefix/lib" QT_QPA_PLATFORM=offscreen
exec /usr/bin/python3 -sP "$prefix/bin/ebook-convert" "$@"
LAUNCHER
chmod 700 "$launcher"
"$launcher" --version
