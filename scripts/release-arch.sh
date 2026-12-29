#!/usr/bin/env bash
# Publish only the package contents. makepkg's .BUILDINFO includes the host's
# entire package list and private paths, which stay in the local build.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
root=$PWD
mapfile -t packages < <(cd packaging/arch && makepkg --packagelist)
[[ ${#packages[@]} == 1 && -f ${packages[0]} ]]
package=${packages[0]}
name=$(basename "$package")
out="$root/release"
mkdir -p "$out"
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
cd "$temp"
bsdtar --no-same-owner -xf "$package" .MTREE
gzip -dc .MTREE | sed '/^\.\/\.BUILDINFO /d' | gzip -n >public-mtree.gz
mv public-mtree.gz .MTREE
# Copy files from the original archive with their ownership and modes intact.
bsdtar --uid 0 --gid 0 -cf payload.tar .MTREE
bsdtar -cf files.tar --exclude=.BUILDINFO --exclude=.MTREE "@$package"
# Rebuild in one pass, including the amended manifest with its original name.
bsdtar -cf "$out/$name" --zstd @payload.tar @files.tar
pacman -Qip "$out/$name" >/dev/null
bsdtar -xf "$out/$name"
for exe in docupilot docupilot-worker; do
  cmp "$root/src-tauri/target/release/$exe" "usr/bin/$exe"
done
test ! -f .BUILDINFO
test -s usr/share/licenses/docupilot/DEPENDENCY_LICENSES.txt
cd "$out"
sha256sum "$name" >SHA256SUMS
sha256sum --check SHA256SUMS
