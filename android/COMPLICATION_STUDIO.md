# Custom complications from the phone

**Connected watch → Custom complications** edits the watch's Custom A to D. The watch supplies the list of readings, checks every rule, works out every preview and holds the saved slots. The phone holds drafts. Editing on the watch works as before, with or without a phone.

## Using it

1. Choose the watch. Everything after that goes to that watch only.
2. Open a slot. Start from a preset or choose source, reading, time, comparison, second condition and what to show. A choice that does not fit stays in its list with the reason.
3. Read the preview. It is the watch's own reading, with its source, the time it is for and when it stops being shown.
4. **Save to watch**. It says saved once the watch has answered. Out of reach, it reads **Save when connected** and waits for up to seven days.
5. On the watch, touch and hold the face, open its complications, and choose HookEcho, then the letter. HookEcho cannot do this step for you.

| Slot says | Meaning |
| --- | --- |
| Saved on the watch | The watch confirmed this rule at the time shown |
| Draft, not on the watch | Kept on this phone. Nothing sent |
| Waiting for the watch | Sent or queued, not confirmed |
| Changed on the watch too | The slot moved on since the draft began. Choose which to keep |
| Not saved | The watch refused it. The reason is shown and the draft is kept |
| Made by another version | Shown as it is, read only |

Discarding a draft, taking the watch's rule and resetting can each be undone with **Restore**. A restored rule is a draft until saved. A saved preview is labelled with its age and is never presented as current.

## Protocol, version 1

The watch app declares the capability `hookecho_rules_v1`. Requests use `MessageClient.sendRequest` to one node on `/hookecho/rules/v1`: UTF-8 JSON, at most 8 KiB, with an answer of at most 64 KiB. A rule is at most 2 KiB of text. The code is `RuleLink.kt` in `:lite`, shared by both apps.

| Field | In | Meaning |
| --- | --- | --- |
| `v` | all | 1. Anything else is answered `version` |
| `id` | all | UUID. The answer repeats it, and an answer to another request is dropped |
| `do` | request | `catalog`, `preview` or `save` |
| `slot` | preview, save | 0 to 3 |
| `rule` | preview, save | `WeatherRule.json()` as text. A save without it clears the slot |
| `store` | save | The watch installation the draft came from |
| `base` | save | The revision the draft came from |
| `op` | save | UUID naming this save. A retry repeats it |

Unknown fields, wrong types and out-of-range values are answered `malformed`. A body over the limit is answered `oversized` without being parsed.

| Status | Meaning |
| --- | --- |
| `ok` | catalog: `store`, `catalog`, and four `slots`. preview: `preview` |
| `saved` | `applied` is the revision this save made; `state` is the slot now |
| `conflict` | `store` or `base` is not the slot's. Nothing changed. `state` is the slot now |
| `invalid` | The watch cannot use the rule, or would lose part of it |
| `failed` | The watch could not write it. Nothing changed. Send again |

A watch app without this protocol answers `unsupported`. The phone then asks for an update and keeps the drafts.

A slot is `{rev, rule?, known, by, at, op}`. Revision 0 was never set. A higher revision without a rule was cleared. `known` is false when this watch build cannot read all of the rule.

**Rules.** v1 and v2 as in [the watch README](wear/README.md#two-conditions-and-first-matching-hour). The catalog lists the versions, and for each window and for a second condition the version it needs. `ruleCatalog()` builds it by asking `WeatherRule.valid()` what goes together, so a new metric, window or preset appears on the phone without a phone change. A new rule *field* needs a phone change; until then such rules are read only there.

**Saving.** `RuleBook` compares `store` and `base` and writes rule, revision and `op` in one commit, for the phone and for the watch's own editor. It remembers 16 `op`s a slot, so a repeated save is answered `saved` and not applied again. The complication is redrawn before the answer is sent. The watch editor saves over the revision it last showed. If the slot has changed, **Custom A changed** offers Keep it or Replace it.

**Revision notice.** After a save the watch writes the DataItem `/hookecho/rules/state`: `{v, store, revs}`. It has no rule, reading or place, because DataItems reach every connected device. An open studio then asks for the slots.

**On the phone.** One file per watch in the no-backup directory. A lower revision from the same store is late and ignored. If the slot turns out to hold a save of ours whose answer was lost, the draft moves onto it. Otherwise a moved slot is a conflict, and its save stops waiting. Requests are given up on after 12 seconds; an answer after that is still taken in. `RuleSyncWorker` retries waiting saves with backoff from 30 seconds, and at once when anything arrives from that watch.

**Previews** run after a half-second pause and every 30 seconds while the slot is open. They read the watch's caches and download nothing. An answer for an earlier draft is dropped. The text can include the reading's place, and goes only to the phone that asked.

## Not covered by the automated tests

Play services, Bluetooth delivery and the system face editor. On a real phone and watch, both built with the same signing key:

- [ ] Update both. A watch with the old build shows **Update HookEcho on this watch** and nothing is sent to it
- [ ] The release watch build is found, not only the debug one (the capability must survive shrinking)
- [ ] Save a v1 and a v2 rule to each of A to D. The face changes within a few seconds
- [ ] The preview matches the face in short and long slots, with stale and missing data too
- [ ] Turn Bluetooth and Wi-Fi off, save, force-stop the phone app, reopen, reconnect. It is saved once
- [ ] Save offline, change the same slot on the watch, reconnect. Both rules are offered
- [ ] Open the slot on the watch, save from the phone, then save on the watch. **Custom A changed** appears and both answers work with the crown
- [ ] Clear on the watch while a phone draft waits. It stays cleared until you choose
- [ ] Two watches: only the chosen one changes. Remove one and add it again
- [ ] Clear the watch app's data with a draft open on the phone. It is a conflict
- [ ] Rotate and use split screen while typing a threshold, and with a save waiting
- [ ] TalkBack through a whole edit, 200 % text, and light and dark
- [ ] Watch battery with a slot left open for ten minutes

### Integration with the watch timeline

The watch and the phone use the same direction and decimal defaults from
the metric registry. For example, choose Hourly → Wind from → Direction,
or Station → Dew point spread. The preview's valid time comes from the
same evaluated sample as the displayed value, including alternate fields
and first-match windows. The next timeline change is a separate time.

Watch drafts keep their starting revision in the editor's saved state.
Opening another editor or refreshing a provider cannot change that base.
Unknown rules are read-only on both devices. A phone save confirmation
must name the expected watch installation, request, slot and applied
revision. If that revision is still current, its operation ID must match.
The phone keeps the draft queued when confirmation is incomplete.

- [ ] Open the same letter in two editors, save a change on the phone,
  then try to clear from the old watch draft. Confirm it asks first.
- [ ] Use the Wind from preset on the phone. Compare the compass label
  and preview time with the watch using the same forecast.
- [ ] Set the phone and watch to different time zones. Verify the preview
  uses the watch's local time for both the valid hour and the next change.
