# Watch self-update (experimental)

When HookEcho on the phone is updated to a new CI build, the paired watch downloads, verifies and installs the matching watch build itself, through Android's public `PackageInstaller` session API. No Shizuku, root, ADB, accessibility service or hidden API is used. **Whether Android installs it without a tap is Android's decision.** Nothing here has been run on a physical watch yet; the steps below are how to find out.

![software updates](software-updates.png)

The image is a rendering test with an illustrative state, not a device screenshot.

## How it works

| Step | Where |
|---|---|
| Phone app replaced → `ACTION_MY_PACKAGE_REPLACED` → WorkManager `AnnounceWorker` | `android/app/.../WatchUpdateSync.kt` (`PhoneUpdatedReceiver`) |
| Phone puts `/hookecho/update` (persistent DataItem): protocol 1, CI build number, commit, version name, version code, watch APK SHA-256. Also `/hookecho/build-info`. | same |
| Watch receives it (or catches up on start / reconnect), decides | `RelayListener.kt` → `WatchUpdater.onAnnouncement`, `UpdatePolicy.decide` |
| Watch downloads `build.json` and `HookEcho-wsv3-wearos.apk` from the immutable release `wsv3-build-N` | `WatchUpdater.download` |
| Verifies: build.json names build N and the same commit; its APK hash equals the phone's recorded hash; file SHA-256; package `io.hookecho.HookEcho`; meta-data `variant=wear`, `build-N`, `sha-<commit>`; declares the watch feature; version code not lower; signing certificate shared with the installed app | `UpdatePolicy.checkManifest`, `checkArchive` |
| Streams the APK into a `MODE_FULL_INSTALL` session, `fsync`, closes, commits with an explicit mutable `PendingIntent` to a non-exported receiver. API 31+: `setRequireUserAction(USER_ACTION_NOT_REQUIRED)` when *Unattended install* is on | `WatchUpdater.install` |
| Status → `InstallStatusReceiver`: success, `STATUS_PENDING_USER_ACTION` (notification + *Confirm install* chip open the system prompt), or failure with the code and message | `WatchUpdater.onStatus` |
| New process → `MY_PACKAGE_REPLACED` → record the build, reschedule the refresh, redraw the tiles and complication, publish `/hookecho/update-status` and `/hookecho/build-info` | `PackageReplacedReceiver`, `WatchUpdater.onReplaced` |
| Phone keeps each watch's report by node id; Settings › Watch › *Software updates* shows them | `WatchRequests.onDataChanged`, `crates/hookecho/src/app/prefs_app/watch_update_ui.rs` |

### Build identity

The Android version code comes from Cargo.toml, so many CI builds share one. Each APK therefore also carries its CI run number and commit:

- `BuildConfig.HOOKECHO_BUILD` and `HOOKECHO_SHA` in both apps, from the workflow's `HOOKECHO_BUILD` and `GITHUB_SHA`. A local build has 0 and "".
- The watch APK also has `io.hookecho.build` and `io.hookecho.sha` meta-data, readable from the file before it is installed. CI checks them with aapt2.
- `BuildConfig.WEAR_APK_SHA256` in the phone app is the hash of the watch APK built in the same CI run. CI builds the watch APK first and fails if the shipped file differs.

Rules: only a higher run number replaces the installed one. Equal version codes are allowed, as Android allows them. A lower build is never installed, not even by hand. The same number from a different commit is refused. A repeated announcement of the same build does nothing. A local build is not replaced unless *Allow over local build* is on.

### Rolling release

`wsv3-latest` is replaced by every CI run, so it cannot serve the build a phone actually runs. Each run now also publishes `wsv3-build-N` (watch APK + build.json), never replaced, and the newest 30 are kept. If a phone runs a build older than that, the watch says "Not published" and does not install anything else.

### Safety limits

- Downloads are https only, from `github.com` and GitHub's release-asset hosts, with every redirect checked. The URL is built from the build number only.
- The APK is capped at 64 MB and build.json at 64 KB.
- The download goes to a `.part` file, is hashed while streaming, then renamed. Only one APK is kept, and it is deleted after success or refusal.
- One pipeline runs at a time (unique work plus an in-process lock). Leftover sessions are abandoned before a new one and after a replace.
- A refused build is not retried by itself. Transient failures retry with exponential backoff (2 min start), at most 4 attempts per build and 10 worker runs.
- Automatic runs need a network and a battery that isn't low. They can be limited to charging, and they wait while the last refresh saw an NWS **Warning** in force at "me". Manual runs skip those waits but not the verification.

## Settings

**Watch** (Settings › Software updates): status · Confirm install (when Android asks) · Sync updates with phone · Unattended install · Grant install permission · Only while charging · Check for updates now · Retry pending update · Watch build · Phone build · Available watch build · Last attempt · Last installer status · Last error · Test: newest CI build · Allow over local build. All are off by default.

**Phone** (Settings › Watch › Software updates (experimental)): Automatically synchronize watch updates · installed phone build · last announcement · Check for updates now · Retry pending watch update · per watch: connected or "Watch disconnected", state, installed watch build, available watch build, last update attempt, last PackageInstaller status, last installation error, unattended and authorization state, model/API/installer of record.

## Physical-device validation

Collect logs on every step:

```
adb -s <watch> logcat -v time HookEchoUpdater:V PackageInstaller:V PackageManager:V ActivityManager:I *:S
adb -s <phone> logcat -v time HookEchoUpdater:V *:S
```

On the watch, `HookEchoUpdater` logs each run (installed build, SDK, maker, model, config), the decision, the download hash, the archive facts, the session id, `requireUserAction`, the installer of record, and every PackageInstaller status with its message. Also record `adb shell dumpsys package io.hookecho.HookEcho | grep -E "versionCode|installerPackageName|lastUpdateTime"` before and after each update.

Use two consecutive CI builds of feat/wsv3-redesign, A and then B, both signed with the CI keystore. Run the steps on a Pixel Watch 4 (Wear OS 5/6, API 34+) and on a Galaxy Watch 8 Classic (One UI Watch, API 34+):

1. **Install A.** `adb install HookEcho-wsv3-wearos.apk` (from `wsv3-build-A`) on the watch, and the phone APK of A on the phone. Open the watch app once. Settings › Software updates › Watch build shows `#A`. Note that adb (shell) is now the installer of record, so Android will probably ask to confirm the first self-update.
2. **Authorize once.** Watch: *Grant install permission* opens the "install unknown apps" page (or app info, if the watch has no such page; the log says which). Allow it, then come back: the chip reads *Granted*. Turn on *Sync updates with phone* and *Unattended install*. Phone: turn on *Automatically synchronize watch updates*.
3. **Update the phone to B** (the phone's own updater, or `adb install -r`). Expect on the phone: `phone app replaced` and `announcing #B`. Expect on the watch, with its app closed: `phone announced #B`, `run`, `downloaded`, `verified`, `session N created; requireUserAction=NOT_REQUIRED`, `committing`, then a status.
4. **Automatic install, app closed.** Record which status came back. `SUCCESS` without a prompt means unattended install worked. `PENDING_USER_ACTION` means Android wanted a tap: the notification appears, and the log names the installer of record. Then `package replaced: now #B` and the phone shows `Successfully updated` and the watch's build #B.
5. **Same version code.** A and B normally share a version code. Confirm step 4 installed B anyway, with `dumpsys` showing the same `versionCode` and a newer `lastUpdateTime`.
6. **Disconnection.** Put the watch in airplane mode (Bluetooth off), update the phone to C, then reconnect. Expect the phone to show "Watch disconnected", and on reconnect the watch logs `phone announced #C` (the DataItem was kept) and updates.
7. **Confirmation fallback.** Turn *Unattended install* off (the session asks for `USER_ACTION_REQUIRED`) and use *Test: newest CI build*, or repeat the first update after a fresh adb install. Expect `PENDING_USER_ACTION`, the notification and the *Confirm install* chip. Confirm, then expect `SUCCESS`. Also try Cancel and expect `FAILURE_ABORTED`, "Installation rejected", and no automatic retry.
8. **Bad files.** (a) Checksum: on a test fork, publish a `wsv3-build-N` whose build.json hash is wrong. Expect "SHA-256 mismatch" and Rejected. (b) Signature: install a debug-signed local build with *Allow over local build* on, then run the test action. Expect "signed with a different key" before any session is created. (c) The phone APK in place of the watch APK: expect "not the Wear OS build".
9. **Recovery after process death.** During a download, `adb shell am force-stop io.hookecho.HookEcho`. Open the app: the log shows `resume: … was interrupted` and the work runs again. During `Installing`, check the session in `adb shell dumpsys package | grep -A3 "Session"`.
10. **Preservation.** Before updating, set non-default settings (site, product, refresh, forecast tile graphs) and add the radar tile, the forecast tile and the complication. After the update, check they are all unchanged and the tile redraws (`notifySurfaces` and `ForecastTile.refresh` run in `onReplaced`).
11. **Both watches.** Repeat 3–4 and 7 on each watch. Record, for each: API level, installer of record before and after the first self-update, and whether later updates needed a tap.
12. **Manual test action.** Watch: *Test: newest CI build* reads `wsv3-latest/build.json` for the newest build number and runs the same pipeline against `wsv3-build-N`, so unattended install can be tested without updating the phone.

What has been checked off the watch:
- The JVM unit tests: `UpdatePolicyTest` on the watch, `WatchUpdateSyncTest` on the phone, and the Rust tests in `watch_update_ui`.
- Both release APKs build.
- A CI-style build carries `build-N` and `sha-<commit>` in the watch manifest, keeps its hash across the phone's Gradle run, and declares both install permissions and both receivers.

None of that shows that Android installs without a tap. Only steps 3–4 and 11 on the real watches can show it.

## Known limits

- Android's rules for installs without a tap: on API 31+ an installer may update apps without user action when it holds `UPDATE_PACKAGES_WITHOUT_USER_ACTION`, the app being updated targets a recent API, and the installer is that app's installer of record or is updating itself. The first update after an adb or Play install will probably ask. A Wear OS build may add its own policy, which the logs will show.
- Wear OS may have no "install unknown apps" page. The grant chip then opens the app's info page, and a manual run commits anyway, so Android asks in its own prompt.
- The *Confirm install* chip works only in the process that received the prompt. After a restart, *Retry* creates a new session.
- Automatic sync needs the phone to be updated as a CI build (`HOOKECHO_BUILD` set). Local builds never announce.
