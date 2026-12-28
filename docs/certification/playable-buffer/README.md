# Radar archive: faster first scan and a playable buffer

Assignment 39. Base `8e04476e` (on `feat/wsv3-redesign` `e332b2fc`).

![A gap in a stretch on a phone, the same at 320 points, and a stretch loading on a desk](buffer.jpg)

## Where the time went

A scan came to the map only once its whole file was down and decoded. On a 6 MB/s link that is
2.1 to 2.5 s, nearly all of it the download; the picture asked for is whole after 14 to 23 % of it.

An archive file is now decoded as it comes, and the tilt on screen is shown as soon as it is whole.
The rest is refined in the background and replaces it. A download that breaks off is taken up from
the byte it had reached, if the server still has the same file (`If-Match`).

## Before and after

Same machine (4 cores, software Vulkan, release build without LTO), same recorded scans of
2013-05-20, served from this process. "Before" is the base with the benchmark added.

| | before, median / p95 | after | change of the median |
|---|---|---|---|
| **6 MB/s, not on the device** | | | |
| KTLX first paint (n=6) | 2498 / 2599 ms | 419 / 435 ms | -83 % |
| KINX first paint (n=6) | 2114 / 2300 ms | 509 / 517 ms | -76 % |
| KTLX scrub, then paint (n=3) | 3445 / 3449 ms | 652 / 667 ms | -81 % |
| KINX scrub, then paint (n=3) | 2872 / 2958 ms | 781 / 791 ms | -73 % |
| KTLX whole volume (n=6) | 2498 / 2599 ms | 2330 / 2414 ms | -7 % |
| KINX whole volume (n=6) | 2114 / 2300 ms | 1976 / 2109 ms | -7 % |
| **No limit but 40 ms a request, not on the device** | | | |
| KTLX first paint (n=12) | 367 / 446 ms | 240 / 363 ms | -35 % |
| KINX first paint (n=12) | 330 / 352 ms | 187 / 231 ms | -43 % |
| **On disk** | | | |
| KTLX first paint (n=12) | 260 / 335 ms | 200 / 286 ms | -23 %, **missed 30 %** |
| KINX first paint (n=12) | 275 / 321 ms | 211 / 259 ms | -23 %, **missed 30 %** |

- Bytes for one cold scan and its neighbours at 6 MB/s: KTLX 9.7 to 9.2 MB, KINX 8.3 to 7.9 MB.
- Stalls on a first lap at 4 frames a second: no limit, 1 (131 and 172 ms) to **0**. At 6 MB/s
  **2 before and 2 after** (7298 to 7146 ms and 6140 to 6007 ms): the link cannot carry four scans
  a second. Loading the stretch first is what the new controls are for.
- Peak memory of the process, no limit: KTLX 995 to 1040 MiB, KINX 983 to 1149 MiB, **more by 5 and
  17 %**; at 6 MB/s KTLX 472 to 405, KINX 683 to 844 MiB. Two volumes are decoded side by side.
- "On disk" at 6 MB/s and a few of the samples without a limit had to download too, before and
  after alike, and are left out of the claim.
- No frame had another scan's time in any run.

## The buffer

- **Phone**: Archive, More, the download arrow. **Desktop**: **Buffer** at the end of the timeline.
  Legacy layout: "Scan buffer..." in the scrubber's menu. Anywhere: "Scan buffer" in the command
  list.
- Each scan on the timeline is marked queued, downloading, decoded, ready, retry or unavailable, by
  shape as well as colour.
- **Play n ready scans** plays the unbroken run around the playhead and no further.
- **From here**, **To here** and **Load** fill a stretch, with its size before it starts, and
  **Stop loading**. **Retry** asks again for the missing ones only.
- The scan on screen comes first, then its neighbours, then the stretch. A newer scrub drops the
  older one. On a metered link only the next scan is fetched unasked, not two each way.
- Linked radars count a scan as ready when each has its own, and a stretch loads both.

The first tilt is not used where it would be wrong: strict linked sets, playback, 3D, column
maximum, sections, altitude slices, user products. Detectors do not take it for a volume.

## Also mended

A strict set on another radar left the old radar's cross-section up beside an empty map for a few
frames. The base does this too; `gpu_strict_playback_survives_scrubs_gaps_and_changes` failed there.

## Tests

- `gpu_buffer_scrubs_breaks_and_gaps`: rapid reversal, a broken download, a missing file, ready
  run, retry, another radar.
- `gpu_phone_buffer_loads_plays_and_retries` (390, 320 and 844 wide), `gpu_desk_buffer_and_linked_radars`.
- `moore_first_tilts_are_the_volumes_own`: early tilt and finished volume equal the ordinary
  decoder's, on both kinds of archive file.
- The strict playback, late archive answer and archive browser tests pass.
- Workspace: 3167 passed, 0 failed (one clock-type rule in the new test file was mended after the
  full run and passed again by itself); clippy with warnings denied, the wasm and the Android checks pass.

## Limits

- Not run on a phone or a real archive link; the link's speed was made by the test's own server.
- In a browser the whole file still comes at once: no early tilt there.
- A tilt high in the volume comes early only until half of the cuts are down.
- The buffer bounds what is on the link and in the volume cache as before; graphics memory was not
  measured separately.
