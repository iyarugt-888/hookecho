# Android warning delivery and diagnostics

Base: `19c9f48f70a0bd40e0ac4aa4e16d5a172206f17b` (`integration/station-watch`, the successor of
`3e9e2c5`). Roadmap: mobile M2.

## How a saved place becomes a notification

1. The app writes `config/settings.json`. `Nws.watched` reads its markers (point, plus six rim
   points when there is a radius) and drawn zones (centre plus sampled vertices).
2. One of three schedules asks for a check: `AlertService` (foreground, 5 min, 1 min during a
   warning), `AlertAlarm` (exact alarm, 5 min) or `AlertWorker` (WorkManager, 15 min).
3. `AlertPoll.run` takes one lock, reads the delivered-alert record from disk, runs `AlertPass`,
   and writes the record and the delivery-health record back.
4. `AlertPass` asks for the states' polygon alerts and tests them against each whole circle or
   zone, then asks `?point=` for alerts that only name zones.
5. `AlertService.sink` posts to the watch, warning or emergency channel.

## Bulletin expiry and home-screen coverage

The phone reads the NWS CAP message's `expires` timestamp with its UTC offset. A warning at or past this deadline cannot start an active notification. Android receives the remaining milliseconds as the notification timeout, so removal does not depend on a later successful connection. A revised deadline for the same identifier updates a visible notification silently. The delivery log retains the deadline across restarts. Cancellation messages can still correct an earlier notification, and a superseded identifier cannot take its slot back.

If the expiry is missing or malformed, normal delivery and the existing two-verified-pass retirement rule still apply. The phone does not substitute the estimated event end time. A disappearing notification never establishes that a location is safe.

The saved-point widget displays a timestamp and available bulletin expirations. A failed point or expired bulletin marks the check partial. Warnings from other points remain visible. This is a snapshot from the last widget update. Android can defer the next refresh.

For a hardware check, deliver a short-lived test bulletin on an isolated fixture server, disconnect the phone and observe the notification through its deadline. Repeat with a later deadline before disconnecting and check for silent revision. Validate actual removal separately from the Robolectric timeout property.

## Defects found and fixed

| Before | Now |
| --- | --- |
| **The backup alarm never checked anything.** It made its requests on the main thread, Android refused them (`NetworkOnMainThreadException`), the exception was swallowed, and the health line reported a successful poll. | The check runs on a thread under `goAsync`, with a 45 s limit on the pass. |
| A failed request, an HTTP error or a Wi-Fi login page counted as "no alerts", and as a poll. | Each is a recorded failure. "Last check" in the settings panel moves only after a pass that reached every place. |
| The service kept its own in-memory list of delivered IDs. It announced again what the alarm or worker had just shown, and overwrote their list. | One lock and one record on disk. Backups stand aside while a check is running or has just finished. |
| An answer for a place moved or deleted while the request was in flight was still announced. | The places are read again before anything is announced or marked verified. |
| An alert refused by a denied permission was marked delivered and never appeared. | It stays undelivered and appears after the grant. |
| Every official update stacked a new notification beside the outdated one. | An update still sounds, in the notification of the alert it replaces. |
| A cancelled or expired warning stayed on screen as if in effect. | A `Cancel` message replaces it. An alert that leaves the active list is relabelled "Ended", silently, after two verified passes. |
| One alert over two saved places named only the first. | One notification names both. |
| The delivered list dropped its oldest ID at 200, active or not. | An alert still active is never dropped. |
| `Test` and `Exercise` messages could notify. | Only `Actual` messages do. |
| At Android 15's limit the service notification just vanished. | A dismissible notice says so, and the alarm is re-armed. |
| Only the centre's state was asked for polygons. | States under the rim are looked up (once, cached) and asked for too. |

## Delivery health

`DeliveryHealth` is a local record: last successful verification per place, last run and the
schedule that made it, last failure (reason, time, schedule), consecutive failures, the last
Android 15 timeout, and the service's next check. Permissions, blocked channels, background
restriction and Data Saver are read live. A place is keyed by its geometry, so moving or resizing
it starts it at "not verified yet".

It is shown on `AlertHealthActivity`, reached by tapping the watch's own notification (whose text
now summarises the last check) or from Android's notification settings for HookEcho. The Rust panel
and its `AlertAlarm.health` line keep their format; no Rust or watch file changed.

After a failure the service retries at 1, 2, then 4 minutes, up to its normal cadence. The alarm
and worker keep theirs.

## Evidence

**Before**, on the base commit, the original `AlertAlarm.onReceive` under Robolectric (API 35)
with a URL handler that records the calling thread and refuses the main thread as Android does:

```
BEFORE requests on main=[true, true] health=true false false 49 299975 -1
```

Both requests were on the main thread and refused; the fourth field still claims a poll 49 ms ago.
`AlertStackTest.theAlarmChecksOffTheMainThreadAndReArms` covers this now.

**Live service**, 2026-12-24: three places (Texas coast with a 15 mi radius, Minnesota border with
25 mi, London) against the real `api.weather.gov`. The one active alert, a zone-only Freeze Watch,
was announced once over two passes. First pass 19 requests in 6.5 s, second 17 in 3.1 s. London
answered HTTP 400, which led to the "outside the area" result. `message_type=cancel` was accepted
but returned nothing that day, so no real `Cancel` message has been through this code.

```sh
cd android
./gradlew :app:testDebugUnitTest :app:assembleDebug
```

| Required case | Test |
| --- | --- |
| Android 15 timeout | `AlertStackTest.android15sTimeLimitStopsTheServiceAndLeavesTheAlarm`, `aRefusedStartIsRecordedNotFatal` |
| Denied permissions | `deniedNotificationsHoldTheAlertBack`, `deniedExactAlarmsFallBackAndSaySo` |
| Old response after a location change | `AlertPassTest.anAnswerForAPlaceThatMovedIsDropped`, `DeliveryHealthTest.movingOrResizingAPlaceStartsItsRecordAgain` |
| Zone and polygon alerts | `aZoneAlertAtASavedPointIsAnnouncedOnce`, `aPolygonInsideAWatchCircleIsAnnounced`, `aPolygonCrossingADrawnZoneIsAnnounced` |
| Network loss | `aFailedRequestIsNeverNoAlerts`, `aDeadNetworkIsGivenUpOnQuickly`, `aFailedCheckIsNotReportedAsAPoll` |
| Reboot | `aRebootReArmsWithoutRepeatingAnything` |
| Overlap and restart | `overlappingSchedulesAnnounceOnce`, `aZoneAlertAtASavedPointIsAnnouncedOnce` |
| Updates and cancellations | `anOfficialUpdateIsAnnouncedInTheSameNotification`, `aCancellationReplacesTheAlertAndIsNotAWarning` |

`:app:lintDebug` reports one error, in `RadarTile.kt`, which is unchanged from the base.

## Not verified: needs a physical phone

No device or emulator was available (no KVM). Robolectric runs the framework's Java code, not the
system server, so none of these is claimed:

| Check | Phone |
| --- | --- |
| Six real hours of `dataSync`, the real `onTimeout`, and the refused restart | Pixel, Android 15+ |
| The alarm firing in deep Doze, and whether the network stays up for the whole pass without the battery exemption (`adb shell dumpsys deviceidle force-idle`) | Pixel and Samsung |
| One UI's app-sleep lists stopping the alarm and worker | Samsung |
| A cold reboot with the phone locked, then unlocked | Pixel and Samsung |
| Sound, vibration, Do Not Disturb bypass and the bridged watch buzz per channel | Pixel and Samsung |
| "Additional settings in the app" appearing in notification settings, and the health screen's layout, dark theme and TalkBack | Pixel and Samsung |
| Battery cost of the 1, 2, 4 minute retries on a phone that is offline for hours | either |

Known limits: an update announced while quiet hours are on rewords the notification without
sounding unless it is an emergency. "Ended" means the alert left the active list; the service does
not say whether it expired or was cancelled.

## 2026-12 pass: one notification per event, lapses said aloud

| Before | Now |
| --- | --- |
| A message an update had already replaced was announced beside it when a reply listed both, or when a slower endpoint still offered the old one. | It is dropped. IDs an update names are remembered even when the phone never saw them. |
| After a spell offline, an update whose `references` name only messages the phone missed opened a second notification for the same event. | The VTEC event number finds the notification it carries on. Two parts of one event that are both in effect keep their own. |
| Quiet hours silenced destructive thunderstorm warnings, flash flood emergencies, PDS text and observed tornadoes, although the setting promises the escalated ones come through. | The top tier reads the same tags and words as the desktop's. |
| A reboot cleared warnings still in effect and they never came back. | They return on the first check, silently. One dismissed before the reboot comes back too: Android does not say which were dismissed. |
| An update for a notification no longer on screen could sound, because `setOnlyAlertOnce` only covers one that is. | It is also grouped so that only a summary may sound, which is how androidx mutes a notification. |
| Installing an app update ended the service until the app was next opened. | `MY_PACKAGE_REPLACED` restarts it. |
| With the service gone, checks could fail for hours with nothing on screen, and the health page did not call old results old. | After two failed checks and 45 minutes a notice names the places and the last time each was checked, once per lapse. The health page lists them as out of date. |
| Blocked notifications or channels were reported only on a page reached from a notification. | The app says so in a dialog when it is opened, once per change. |
| A saved point exactly on a warning's edge could count as outside. | It counts as inside. |

The battery-optimisation exemption is asked for only from its own button; `switchingOnNeverAsksForTheBatteryExemption`
holds that. `BOOT_COMPLETED` comes after the first unlock, so a phone that restarts overnight checks
nothing until it is unlocked.

Still open, all on a phone: that the grouped form is silent on Samsung, the dialog's order against
the permission prompt at first launch, and the restored notification after a real reboot.
