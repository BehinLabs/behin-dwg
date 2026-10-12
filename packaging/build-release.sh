#!/usr/bin/env bash
# Both release builds: the Windows exe and the Arch package, into dist/.
#   packaging/build-release.sh [--nocheck]
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
"$here/build-windows.sh"
"$here/build-arch.sh" "$@"
