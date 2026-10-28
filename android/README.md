# Behin CAD Viewer for Android

A minimal app over `crates/dwg-android`: open a .dwg/.dxf, pan, zoom (pinch
or mouse wheel), double-tap to fit, switch layouts, layers and dark mode.
It draws on the GPU (OpenGL ES 3.0, `GlDrawingView`); without ES 3.0, or
with "GPU drawing" unticked in the menu, frames come from the Rust software
renderer on a worker thread (`DrawingView`).

## Build

```sh
export ANDROID_NDK_HOME=/path/to/Android/Sdk/ndk/<version>
./build-native.sh            # libdwg_android.so (arm64-v8a, x86_64) + Kotlin bindings
./gradlew assembleDebug      # needs local.properties with sdk.dir=...
```

Rerun `build-native.sh` after changing the Rust side.

## Try it on Waydroid

```sh
adb install -r app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n ir.behinlabs.cadviewer/.MainActivity   # once: makes the app's folder
adb push drawing.dwg /sdcard/Android/data/ir.behinlabs.cadviewer/files/
adb shell am start -n ir.behinlabs.cadviewer/.MainActivity --es path drawing.dwg
adb shell am start -n ir.behinlabs.cadviewer/.MainActivity --es path drawing.dwg \
    --ef zoom 8 --ez cpu true                        # zoomed in 8x, on the CPU
adb exec-out screencap -p > shot.png
adb logcat -s DwgViewer                              # errors
```

Push only after the app has made its folder: a folder made by adb is owned by
the shell and the app cannot read it. `run-as` does not work on Waydroid.
