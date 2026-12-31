# HookEcho for Android

See [Paired radar and weather](PAIRED_RADAR.md) for quick controls, handoff, the Today widget and station and river complications.

The Android app is the **same Rust codebase** as the desktop build, compiled to a `cdylib`
(`libhookecho.so`) and loaded by a `GameActivity` — `android_main` in
[`crates/hookecho/src/lib.rs`](../crates/hookecho/src/lib.rs) is the entry point, and Rust draws
every pixel. The Kotlin is deliberately thin: the activity itself (deep links + predictive back),
the background alert service, and the home-screen widget.

Two more modules sit beside `:app`. [`auto`](auto/README.md) is the Android Auto car screen
(Car App Library templates), packaged inside the phone APK. [`wear`](wear/README.md) is the
standalone Wear OS app. Both draw radar with [`lite`](lite/build.gradle.kts), which holds the Level 3
fetch and the Rust lite raster (`libhookecho_lite.so`).

GameActivity rather than NativeActivity for one reason — GameTextInput is the real system IME.
Its editor state is bridged into egui events by `platform::pump_ime`; nothing upstream does that
for you. It also requires an AppCompat theme (`res/values/themes.xml`) or the activity throws on
creation.

- **Target:** `arm64-v8a`, minSdk 29 (Android 10), Vulkan.
- **What differs from desktop:** storage routes to the app-private data dir
  ([`paths.rs`](../crates/hookecho/src/paths.rs)); native file dialogs are replaced by a fixed
  `exports/` folder ([`dialog.rs`](../crates/hookecho/src/dialog.rs)); the tray, gpsd GPS, and MP4
  export (ffmpeg) are hidden; the UI is a Material 3 layout (map-first, one persistent bottom sheet with snap points, a docked
  toolbar, full-screen surfaces instead of floating windows) rather than the desktop chrome —
  see [`app/mobile/`](../crates/hookecho/src/app/mobile/) and the tokens in
  [`ui/m3.rs`](../crates/hookecho/src/ui/m3.rs); field grids decimate to
  the device's real texture cap. Everything else — the radar/MRMS/HRRR pipelines and every data
  feature — is shared, unchanged.

## Install a CI build

The `feat/wsv3-redesign` workflow publishes two APKs on the fork's rolling
[`wsv3-latest`](https://github.com/iyarugt-888/hookecho/releases/tag/wsv3-latest) release:

| File | Device | Application id |
| --- | --- | --- |
| `HookEcho-wsv3-arm64-v8a.apk` | Phone, Android 10+, arm64. Also the Android Auto screen | `io.hookecho.HookEcho` |
| `HookEcho-wsv3-wearos.apk` | Watch, Wear OS 3+, arm64 or armv7 | `io.hookecho.HookEcho` |

Both carry the same id and the same key because Android only links a phone app and a watch app that
match. They are still two apps: do not install the watch file on a phone.

Phone: open the APK and allow installs from that app, or `adb install -r`. Watch: see
[wear/README.md](wear/README.md#build-and-install). After that the phone offers new builds by itself
and the watch follows its phone.

To see what a file is before installing it, with the SDK's build tools:

```sh
apksigner verify --print-certs HookEcho-wsv3-arm64-v8a.apk   # same signer as the last one?
aapt2 dump badging HookEcho-wsv3-arm64-v8a.apk | head -1     # package and version
```

`INSTALL_FAILED_UPDATE_INCOMPATIBLE`, or "App not installed", means the signer differs from the
installed copy: a local build, a build of `d4vid87/hookecho`, or a fork without the signing secrets,
whose every run signs with a new key. Uninstall first; that erases the app's data. The main
README says [which build comes from where](../README.md#wsv3-test-builds).

## Build locally

Prerequisites:

- Android SDK + NDK (r26+); set `ANDROID_HOME` and `ANDROID_NDK_HOME`
- JDK 17+
- `rustup target add aarch64-linux-android`
- `cargo install cargo-ndk`

Then, from the repo root:

```sh
android/build.sh            # release .so in a debug-signed APK (directly sideloadable)
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

`INSTALL=1 android/build.sh` installs it for you. The Rust library is always
optimised; `build.sh debug` builds an opt-level-0 `.so` with symbols for native crash
hunts, and `build.sh signed` produces a release-signed APK. `FEATURES=profiling
android/build.sh` enables the puffin server (see `crates/hookecho/src/profiling.rs`).

Gradle comes from the committed wrapper (`android/gradlew`), so the Gradle version is identical
locally and in CI. `versionCode`/`versionName` are derived from the workspace `Cargo.toml`
(0.5.0 → `50000`/`0.5.0`) — bump the crate version, not the Gradle file.

## Stores

HookEcho is in no store. The release workflow also builds an AAB, which is what Play takes, but
nothing has been submitted or approved.

F-Droid would refuse the app as it stands: the watch link depends on
`com.google.android.gms:play-services-wearable`, which is not free software, in both `app` and
`wear`. It would need a build flavor without that module. The rest qualifies, with no telemetry and
no other proprietary dependency. Store
listing text and screenshots live in
[`fastlane/metadata/android/en-US/`](fastlane/metadata/android/en-US/).

The recipe in `fdroiddata` (F-Droid's repo, not this one) needs a `sudo`/`prebuild` pair that
produces `libhookecho.so` before Gradle runs — verbatim:

```yaml
    sudo:
      - curl -sSf https://sh.rustup.rs -o /tmp/rustup.sh
      - sh /tmp/rustup.sh -y --default-toolchain 1.96.1 --profile minimal
      - . $HOME/.cargo/env
      - rustup target add aarch64-linux-android
      - cargo install cargo-ndk --version 4.1.2 --locked
    prebuild:
      - . $HOME/.cargo/env
      - cargo ndk -t arm64-v8a -o app/src/main/jniLibs --manifest-path ../Cargo.toml build --release --lib -p hookecho
    ndk: r26d
    subdir: app
    gradle:
      - yes
```

Notes for the MR: the toolchain is pinned (`1.96.1`, matching CI) and `cargo-ndk` is version-pinned
for reproducibility, and `Cargo.lock` is committed so the F-Droid build resolves the same crates
this repo builds against; the `.so` lands in `app/src/main/jniLibs/` and
a Gradle `preBuild` hook deletes anything in that directory that is not `libhookecho.so`.

## First run

A single card opens asking for your home radar, with a **Use my location** button that picks the
nearest one (this is the only place the app asks for the location permission outside chase mode).
It also offers an optional 60-second tour. Both re-run from **Layers → App** and
**Settings → General**.

Background alerting is opt-in from Settings. When it is on, a foreground service polls
`api.weather.gov` for your saved markers (60 s while something is warned, 5 min otherwise) and a
15-minute WorkManager job (`AlertWorker`) runs the same poll as a safety net — it survives process
death, and `BootReceiver` re-arms it after a reboot. Deep-Doze worst case is therefore ~15 minutes;
the app does not ask for a battery-optimization exemption or exact alarms. ntfy.sh push (set a
topic in Settings) still works and is the option that does not cost a permanent notification.

## Status

Phases 0–1 of the port (lib split, Android entry, platform gating, storage, touch input, CI) are in
place. On-device polish (soft-keyboard IME, drawer toolbox, JNI GPS, Storage-Access-Framework
import, Play Store) is tracked as deferred work in the port plan. The APK build itself runs in the
release workflow; a physical device is needed to exercise the GUI.
