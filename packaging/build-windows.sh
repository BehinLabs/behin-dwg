#!/usr/bin/env bash
# Build the portable Windows GUI (behin-dwg-view.exe): static, no DLLs to ship.
#
#   packaging/build-windows.sh [--cli]
#
# --cli also builds behin-dwg.exe. The result is copied to dist/.
# Needs: the x86_64-pc-windows-gnullvm Rust target and llvm-mingw
# (default /opt/llvm-mingw; override with LLVM_MINGW=/path).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

target=x86_64-pc-windows-gnullvm
llvm_mingw="${LLVM_MINGW:-/opt/llvm-mingw}"
packages=(-p behin-dwg-viewer)
bins=(behin-dwg-view)
if [[ "${1:-}" == "--cli" ]]; then
  packages+=(-p behin-dwg-cli)
  bins+=(behin-dwg)
fi

if [[ ! -x "$llvm_mingw/bin/x86_64-w64-mingw32-clang" ]]; then
  echo "llvm-mingw not found in $llvm_mingw (set LLVM_MINGW)" >&2
  exit 1
fi
if ! rustup target list --installed 2>/dev/null | grep -qx "$target"; then
  echo "Rust target missing: rustup target add $target" >&2
  exit 1
fi

export PATH="$llvm_mingw/bin:$PATH"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
# Static C runtime, no symbols, no build paths in the binary.
export RUSTFLAGS="-C target-feature=+crt-static -C link-arg=-static -C strip=symbols --remap-path-prefix=$root=/build --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup"

cargo build --release --locked --target "$target" "${packages[@]}"

mkdir -p dist
for b in "${bins[@]}"; do
  src="target/$target/release/$b.exe"
  case "$b" in
    behin-dwg-view) dst="dist/behin-dwg-view-x86_64-windows.exe" ;;
    *) dst="dist/$b-x86_64-windows.exe" ;;
  esac
  cp -f "$src" "$dst"
  echo "built $dst ($(du -h "$dst" | cut -f1))"
done

# Only Windows system DLLs should be imported.
echo "imports:"
x86_64-w64-mingw32-objdump -p "target/$target/release/behin-dwg-view.exe" \
  | awk '/DLL Name/ {print "  " $3}' | sort -u
