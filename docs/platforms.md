# Platforms

What runs where, how far it is tested, and what an Apple port would take. "CI" means a workflow in
this repository runs it; "never" means nobody has reported doing it, not that it fails.

## Tested today

| System | Builds in CI | Tests in CI | Runs the real thing in CI | On real hardware |
| --- | --- | --- | --- | --- |
| Linux x86-64 (Ubuntu 22.04 for packages, `ubuntu-latest` for tests) | `ci.yml`, `release.yml` | whole workspace, clippy | icon smoke, golden images on software Vulkan | no recorded matrix |
| Windows x86-64 (`windows-latest`) | `ci.yml`, `release.yml`, WSV3 workflow | whole workspace, clippy | icon smoke, no window | no recorded matrix |
| macOS arm64 (`macos-latest`), experimental | `release.yml` | none | version, icon and one off-screen render, which may fail without failing the job | never |
| Browser, WebGPU and WebGL2 | `ci.yml`, `demo.yml` | page scripts, wasm type check | headless Chrome on software graphics | Chrome only; Firefox and Safari have no recorded run |
| Android phone arm64 | `release.yml`, WSV3 workflow | Kotlin tests on the JVM | none: no emulator | demos recorded on a Galaxy S24 Ultra |
| Wear OS arm64 and armv7 | WSV3 workflow | Kotlin tests on the JVM, layout renders | none | see [certification](certification/wearos/README.md) |
| Android Auto | inside the phone APK | template and layout tests on the JVM | none | never |
| Server (`--serve`, container) | `release.yml` | with the workspace | `--version` in the image | no recorded matrix |

- `ci.yml` runs on `main` and on pull requests. **A push to `feat/wsv3-redesign` runs only the Kotlin
  tests before it publishes.** The Rust tests, clippy and the browser build are run by hand there.
- Linux arm64, Windows arm64 and Intel Macs have no build. Nothing in the code rules them out.
- Differences between systems sit behind `cfg` in a few files: `platform.rs`, `paths.rs`, `rt.rs`,
  `dialog.rs`, `tray.rs`. macOS shares the desktop code and has its own lines only in `Cargo.toml` (the
  Metal backend). It has no installer, notarization or self-update.

## iPhone, iPad and Apple Watch

**There are no native Apple mobile apps.** This is an open gap in the product, and this section is an
estimate, not a start on closing it. ROADMAP.md lists iOS under what is not planned. Today an iPhone
or iPad can only use the browser version; an Apple Watch has nothing.

### What was checked

With Rust 1.100 on Linux, 2026-12-29, without Xcode. Type checks only: nothing was linked or run.

| Crate | `aarch64-apple-ios` | `aarch64-apple-watchos` |
| --- | --- | --- |
| `nexrad-level3`, `hookecho-lite` | passes | passes |
| `hdf5lite` | passes | not tried |
| `wxdata` | stops: `aws-lc-sys` needs `xcrun` | not tried |
| `hookecho` | not tried; it depends on `wxdata` | not planned |

So the radar decoder and the raster the Android watch draws with are ready to be called from Swift.
Everything above them on the watch is Kotlin (about 21,000 lines in `android/wear`, 2,000 in
`android/lite`) and would be written again.

### What stands in the way

- **Hardware and account.** A Mac with Xcode, an iPhone and an Apple Watch, and a paid Apple
  Developer membership. Free signing expires after a week. Without devices there is no honest way to
  claim it works, which is the reason ROADMAP.md gives.
- **Signing in CI.** Certificates and profiles as repository secrets, and a macOS job.
- **Licences.** The project is MIT. Its iOS dependency tree has no GPL or LGPL. `symphonia` (MP3 alert
  sounds) and `option-ext` are MPL-2.0: that can ship in an App Store app if their source stays
  available and the notices are shown. Fonts and map data need the same notices as on Android. This is
  a reading of the crate metadata, not legal advice.
- **Apple's rules.** Plugins that run other programs, the self-updater and the JNI code have to be left
  out. Critical Alerts, the ones that sound through silent mode, need an entitlement that Apple grants
  case by case, and nobody has asked. Background refresh happens when iOS decides, so warnings need a
  push server. HookEcho has none, by design. That is the hardest question here, and it is about the
  product, not the code.
- **App review.** Nothing has been submitted, so there is nothing to say about approval.

### Backlog, in order

Each step is useful by itself, and the port can stop after any of them.

| # | Step | Needs | Done when |
| --- | --- | --- | --- |
| A1 | CI type check of `nexrad-level3`, `hdf5lite` and `hookecho-lite` for iOS and watchOS | nothing | the job fails when one of them gains an Android or Linux dependency |
| A2 | A C interface for `hookecho-lite`'s raster in `hookecho-ffi`, beside the JNI one, with the same tests | nothing | a C program on Linux draws the scan the Kotlin tests draw, byte for byte |
| A3 | Decide how warnings arrive with the app closed: a push relay someone hosts, or none, and say so | the owner | written in ROADMAP.md |
| A4 | An XCFramework from A2, with a Swift package around it | a Mac | a Swift test decodes the N0B fixture on a simulator |
| A5 | Watch app, first version: nearest radar loop, scan age, warnings for one place, one complication | A3, A4, a watch | a week of use on one physical watch, with missed updates counted |
| A6 | `wxdata` and `hookecho` for iOS: an entry point beside `android_main`, touch, keyboard and safe areas | a Mac, an iPhone | live radar and one saved place on a physical iPhone |
| A7 | Location, notifications, files and a widget in Swift | A6 | the alert tests of the Android app have an iOS counterpart |
| A8 | TestFlight, then a store listing | A5 or A7, membership | the owner submits it |

A1 and A2 can be done on any computer. A2 is also what any other native client would call.
