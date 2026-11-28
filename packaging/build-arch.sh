#!/usr/bin/env bash
# Build the Arch Linux package (behin-dwg-tools: behin-dwg-view + behin-dwg) from this tree.
#
#   packaging/build-arch.sh [--nocheck] [--install]
#
# --nocheck  skip the test run in check()
# --install  pacman -U the result afterwards (asks for sudo)
# The package is copied to dist/.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root/packaging/arch"

args=(-f --noconfirm)
install=0
for a in "$@"; do
  case "$a" in
    --nocheck) args+=(--nocheck) ;;
    --install) install=1 ;;
    *) echo "unknown option: $a" >&2; exit 2 ;;
  esac
done

# A fresh copy of the tree each time.
rm -rf src pkg
rm -f ./*.pkg.tar*

makepkg "${args[@]}"

mkdir -p "$root/dist"
pkgs=(./*.pkg.tar*)
cp -f "${pkgs[@]}" "$root/dist/"
for p in "${pkgs[@]}"; do
  echo "built dist/$(basename "$p") ($(du -h "$p" | cut -f1))"
done

if [[ $install == 1 ]]; then
  sudo pacman -U --noconfirm "${pkgs[@]}"
fi
