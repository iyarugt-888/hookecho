# The shipped tornado marker on unseen events

`docs/verification/detector-evidence.md` found that the shipped marker had no held-out evidence: every manifest had been read while choosing at least one of its rules. This is a fresh set for it. The protocol and the windows below were committed before any window was run.

## Protocol

**Frozen.** `protocol.json` holds a digest of every detector source file the marker depends on, the text of each of its 14 rules, the switches (HRRR environment gate and every low-level pass on, as the app ships), the draw's settings and a digest of the windows. `holdout.py run` and `score` refuse to go on if any has changed. No threshold is read, swept or changed.

**Events.** NOAA Storm Events for January to August 2026, the months published on 2026-11-19. The corpus ends in 2025, so no window shares an event with it. Any convective day (12Z to 12Z) named anywhere in the repository at the draw's commit is left out as well, on every radar, since one outbreak crosses many. That also drops days named for other reasons, such as the dates of notes; it is meant to be too strict rather than too loose.

**Designs.** Drawn at random with a fixed seed, no radar-day twice, never pooled:

| Design | Windows | Drawn from |
|---|---|---|
| severe | 50 | radar-days with a tornado, hail or thunderstorm wind report within 150 km |
| quiet | 40 | radar-days with none |
| nontornadic | 40 | radar-days with five or more such reports and no tornado |
| qlcs | 40 | tornadoes whose NWS narrative names a line, bow or QLCS and no supercell |
| supercell | 40 | tornadoes whose narrative names a supercell and no line |
| distant | 30 | tornadoes 100-150 km from their nearest radar |
| weak | 40 | EF0, EF1 and unrated tornadoes within 100 km |

`severe` and `quiet` are drawn first, so the other designs do not thin their pools. Tornado windows open 35 minutes before the tornado and run 12 volumes; the others run 8.

**Storm types** are the NWS's words, not a reading of the radar or of the detector: `labels.csv` gives the words, and whether they come from the event's own narrative or from the episode's, which covers every storm of the day and is weaker. A narrative naming both types is `mixed`, one naming neither `unlabelled`.

**Truth.** One row a tornado: Storm Events rows that continue one tornado into the next county are joined. A marker verifies on a tornado within 10 km of its path, from 15 minutes before it began to 15 after it ended. A tornado down only between two scans is counted apart, not as a miss. The backtest's storm reports and survey paths are used twice only: to count how often they repeat a tornado, and to keep a marker that lies on one from being called false (`only_reported`).

**False alarms.** Per marker, per track and per radar-hour, where a gap in the archive is not radar time.

**Lead.** The share of tornadoes whose track was already drawn N minutes before, over every tornado watched for N minutes, misses included. Medians are of found tornadoes, by Kaplan-Meier: a marker already there on the first scan is a lead of at least that long, not of exactly that long.

**Intervals.** 95%, bootstrap over convective days. Where every day agrees, Wilson or Poisson.

**Used once.** Reading these results to choose a rule makes this set development data, and `provenance.json` should then list it so.
