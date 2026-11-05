#!/bin/sh
# Builds the optimized release library (arm64-v8a + x86_64) and a signed
# release APK. The keystore and its passwords are asked for here (or taken from
# CAD_KEYSTORE, CAD_KEY_ALIAS, CAD_KEYSTORE_PASSWORD, CAD_KEY_PASSWORD) and are
# never written to disk. Needs ANDROID_NDK_HOME and cargo-ndk.
# Which fonts ship (asked, or CAD_FONTS): all of fonts.zip, free (without the
# commercial ones listed in app/fonts-nonfree.txt) or none; the free fonts in
# app/fonts-free ship with all and free. fonts.zip is not in git: app/fonts.zip,
# or the path in CAD_FONTS_ZIP. (CAD_SHX_FONTS and CAD_SHX_FONTS_ZIP, the
# earlier names, still work.)
# Output: android/app/build/outputs/apk/release/app-release.apk
set -eu
here=$(cd "$(dirname "$0")" && pwd)

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    echo "build-release.sh: set ANDROID_NDK_HOME" >&2
    exit 1
fi

CAD_FONTS=${CAD_FONTS:-${CAD_SHX_FONTS:-}}
if [ -z "$CAD_FONTS" ]; then
    printf 'Fonts to ship: all, free (without commercial ones) or none [all]: ' >&2
    read -r CAD_FONTS
    CAD_FONTS=${CAD_FONTS:-all}
fi
case $CAD_FONTS in
    all | free | none) ;;
    *)
        echo "build-release.sh: fonts must be all, free or none, not '$CAD_FONTS'" >&2
        exit 1
        ;;
esac
fonts_zip=${CAD_FONTS_ZIP:-${CAD_SHX_FONTS_ZIP:-$here/app/fonts.zip}}
case $fonts_zip in "~/"*) fonts_zip=$HOME/${fonts_zip#"~/"} ;; esac
# Checked here, not after the long native build.
if [ "$CAD_FONTS" != none ] && [ ! -f "$fonts_zip" ]; then
    echo "build-release.sh: no font archive at $fonts_zip (set CAD_FONTS_ZIP, or choose none)" >&2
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
nice ./gradlew assembleRelease -Pfonts="$CAD_FONTS" -PfontsZip="$fonts_zip"
echo "Built $here/app/build/outputs/apk/release/app-release.apk (fonts: $CAD_FONTS)"
