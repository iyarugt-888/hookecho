#!/usr/bin/env bash
# Build the Wear OS app: the Rust lite raster for both watch ABIs, then the APK.
#   android/build-wear.sh            debug-signed release APK (sideload with adb over Wi-Fi)
#   INSTALL=1 android/build-wear.sh  ...and install it on the connected watch
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here/.."
cargo ndk -t arm64-v8a -t armeabi-v7a -P 30 -o android/lite/src/main/jniLibs \
  build --release --lib -p hookecho-lite
cd "$here"
./gradlew :wear:testReleaseUnitTest :wear:assembleRelease --no-daemon
apk=wear/build/outputs/apk/release/wear-release.apk
echo "built $apk"
if [ "${INSTALL:-0}" = 1 ]; then adb install -r "$apk"; fi
