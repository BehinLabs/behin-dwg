#!/bin/sh
# Builds the optimized release library (arm64-v8a + x86_64) and a signed
# release APK. The keystore and its passwords are asked for here (or taken from
# CAD_KEYSTORE, CAD_KEY_ALIAS, CAD_KEYSTORE_PASSWORD, CAD_KEY_PASSWORD) and are
# never written to disk. Needs ANDROID_NDK_HOME and cargo-ndk.
# Output: android/app/build/outputs/apk/release/app-release.apk
set -eu
here=$(cd "$(dirname "$0")" && pwd)

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    echo "build-release.sh: set ANDROID_NDK_HOME" >&2
    exit 1
fi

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
nice ./gradlew assembleRelease
echo "Built $here/app/build/outputs/apk/release/app-release.apk"
