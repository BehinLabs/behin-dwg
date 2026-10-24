#!/bin/sh
# Builds libdwg_android.so for the app and generates its Kotlin bindings.
# Needs cargo-ndk and ANDROID_NDK_HOME. ABIs: arm64-v8a (phones), x86_64
# (Waydroid, emulators); override with ABIS="arm64-v8a".
set -e
here=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$here")
cd "$root"
targets=""
for a in ${ABIS:-arm64-v8a x86_64}; do targets="$targets -t $a"; done
cargo ndk $targets -P 24 -o "$here/app/src/main/jniLibs" build -p dwg-android --release
# A dependency's own dylib that libdwg_android.so does not link to.
rm -f "$here"/app/src/main/jniLibs/*/libproj4rs-*.so
# The release library is stripped, so the bindings come from a host build.
cargo build -p dwg-android
cargo run -q -p dwg-android --features bindgen --bin uniffi-bindgen -- \
    generate --library target/debug/libdwg_android.so --language kotlin \
    --no-format --out-dir "$here/app/src/main/java"
