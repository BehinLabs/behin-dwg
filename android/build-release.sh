#!/bin/sh
# Builds the optimized release library (arm64-v8a + x86_64) and a signed
# release APK. The keystore and its passwords are asked for here (or taken from
# CAD_KEYSTORE, CAD_KEY_ALIAS, CAD_KEYSTORE_PASSWORD, CAD_KEY_PASSWORD) and are
# never written to disk. Needs ANDROID_NDK_HOME and cargo-ndk.
# Which SHX fonts ship (asked, or CAD_SHX_FONTS): all of fonts.zip, free
# (without Autodesk's, listed in app/fonts-autodesk.txt) or none. fonts.zip is
# not in git: app/fonts.zip, or the path in CAD_SHX_FONTS_ZIP.
# Output: android/app/build/outputs/apk/release/app-release.apk
set -eu
here=$(cd "$(dirname "$0")" && pwd)

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    echo "build-release.sh: set ANDROID_NDK_HOME" >&2
    exit 1
fi

if [ -z "${CAD_SHX_FONTS:-}" ]; then
    printf 'SHX fonts to ship: all, free (without Autodesk'"'"'s) or none [all]: ' >&2
    read -r CAD_SHX_FONTS
    CAD_SHX_FONTS=${CAD_SHX_FONTS:-all}
fi
case $CAD_SHX_FONTS in
    all | free | none) ;;
    *)
        echo "build-release.sh: SHX fonts must be all, free or none, not '$CAD_SHX_FONTS'" >&2
        exit 1
        ;;
esac
fonts_zip=${CAD_SHX_FONTS_ZIP:-$here/app/fonts.zip}
case $fonts_zip in "~/"*) fonts_zip=$HOME/${fonts_zip#"~/"} ;; esac
# Checked here, not after the long native build.
if [ "$CAD_SHX_FONTS" != none ] && [ ! -f "$fonts_zip" ]; then
    echo "build-release.sh: no SHX font archive at $fonts_zip (set CAD_SHX_FONTS_ZIP, or choose none)" >&2
    exit 1
fi
fonts_zip=$(cd "$(dirname "$fonts_zip")" 2>/dev/null && pwd)/$(basename "$fonts_zip")

if [ -z "${CAD_KEYSTORE:-}" ]; then
    printf 'Keystore path: ' >&2
    read -r CAD_KEYSTORE
fi
# A leading ~ is not expanded inside a variable.
case $CAD_KEYSTORE in "~/"*) CAD_KEYSTORE=$HOME/${CAD_KEYSTORE#"~/"} ;; esac
if [ ! -f "$CAD_KEYSTORE" ]; then
    echo "build-release.sh: no keystore at $CAD_KEYSTORE" >&2
    exit 1
fi
if [ -z "${CAD_KEY_ALIAS:-}" ]; then
    printf 'Key alias: ' >&2
    read -r CAD_KEY_ALIAS
fi
if [ -z "${CAD_KEYSTORE_PASSWORD:-}" ]; then
    printf 'Keystore password: ' >&2
    stty -echo
    trap 'stty echo' EXIT INT TERM
    read -r CAD_KEYSTORE_PASSWORD
    stty echo
    trap - EXIT INT TERM
    echo >&2
fi
# The key's own password defaults to the keystore's (see app/build.gradle.kts).
CAD_KEYSTORE=$(cd "$(dirname "$CAD_KEYSTORE")" && pwd)/$(basename "$CAD_KEYSTORE")
export CAD_KEYSTORE CAD_KEY_ALIAS CAD_KEYSTORE_PASSWORD
[ -z "${CAD_KEY_PASSWORD:-}" ] || export CAD_KEY_PASSWORD

nice "$here/build-native.sh"
cd "$here"
nice ./gradlew assembleRelease -PshxFonts="$CAD_SHX_FONTS" -PshxFontsZip="$fonts_zip"
echo "Built $here/app/build/outputs/apk/release/app-release.apk (SHX fonts: $CAD_SHX_FONTS)"
