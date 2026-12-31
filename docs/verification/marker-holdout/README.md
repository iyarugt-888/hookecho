# The shipped tornado marker on unseen events

`docs/verification/detector-evidence.md` found that the shipped marker had no held-out evidence: every manifest had been read while choosing at least one of its rules. This is a fresh set for it. The protocol and the windows below were committed (37be110) before any window was run.

## Results

Run 2026-12-25. 271 of 280 windows scored; the archive has no radar data for the other nine (six of KLIX, one each of KCYS, KVAX and KAKC). Every table, with storm type, rating and distance: [results.md](results.md). Never pool the rows: each design has its own base rate.

| Design | Radar-hours | Tornadoes found | POD | FAR, per track | False tracks an hour |
|---|---|---|---|---|---|
| Any severe day | 35.0 | 2 of 11 | 0.18 [0.00, 0.50] | 0.75 [0.00, 1.00] | 0.26 [0.00, 0.65] |
| Quiet day | 35.2 | none occurred | | none drawn | 0 [0, 0.10] |
| Severe, no tornado | 26.5 | none occurred | | 1.00, 22 of 22 | 0.83 [0.20, 1.65] |
| Squall line (QLCS) | 47.0 | 34 of 142 | 0.24 [0.11, 0.44] | 0.68 [0.61, 0.78] | 2.47 [1.30, 3.88] |
| Supercell | 42.4 | 59 of 113 | 0.52 [0.38, 0.71] | 0.31 [0.21, 0.41] | 1.11 [0.64, 1.62] |
| Distant, 100-150 km | 33.0 | 17 of 59 | 0.29 [0.16, 0.50] | 0.71 [0.49, 0.85] | 2.43 [0.76, 4.83] |
| Weak, EF0-EF1 and unrated | 42.3 | 30 of 86 | 0.35 [0.23, 0.48] | 0.66 [0.49, 0.79] | 1.91 [1.00, 3.09] |

What they support:

1. **It works best on supercells and misses about three of four squall-line tornadoes.** The intervals of the two designs overlap a little, so the size of the gap is uncertain.
2. **It drew nothing on quiet days** in 35 hours. The true rate could still be up to 0.10 tracks an hour.
3. **On severe days without a tornado all 22 tracks were false,** from 6 of 39 windows.
4. **"Likely" and above is rare.** It found 0 to 10% of the tornadoes in each design. In the whole run it drew 30 tracks, 9 of them false, and none on the quiet days or the severe days without a tornado.
5. **Lead is short.** Of supercell tornadoes watched for 10 minutes beforehand, 24% [15, 33] already had their track; of squall-line tornadoes, 6% [1, 12]. Median whole-track lead of the tornadoes it found: 7 and 3 minutes. Medians leave out the missed ones.

What they do not:

- **POD on an ordinary severe day.** 11 tornadoes give 0.00 to 0.50. The development figure, 0.40 [0.18, 0.60], is neither confirmed nor refuted.
- **September to December,** which Storm Events had not published. Autumn and winter lines are missing.
- **Storm type for many.** 45 of 59 distant tornadoes and 61 of 86 weak ones have a narrative that names none. No radar analyst labelled anything.
- **Tornadoes nobody reported.** A marker on one counts as false, so FAR may be too high.

About the truth: 976 report and survey rows stood for 411 tornadoes counted in the windows; 578 rows repeated a tornado already counted, and 29 matched none in the record. Nine markers lay only on such a row and are counted neither way. Six weak tornadoes were down only between two scans and are not misses.

**Changed after the first scoring,** which had 264 windows. Seven had failed because the storm-report server dropped the connection, which has nothing to do with the marker; `holdout.py retry` ran exactly those, with the same program. Intervals of zero width, where one day held every tornado, are now left out. No rule, threshold, window or match changed.

## Errors found in the scoring on 2026-12-29

An audit of `holdout.py`. The marker, the windows and the two results files are untouched: these are corrections to how the figures above should be read, worked out from `results.json`, not a new test. The scorer is fixed for the next set, [marker-holdout-2027](../marker-holdout-2027/README.md).

- **Some tornadoes are counted twice.** Two radars' windows can watch one tornado. The counts are of tornado-radar pairs: the 142 squall-line pairs are 132 tornadoes, of which 34 were found from some radar; the 113 supercell pairs are 103, 59 found; severe 11 are 10, 2 found; weak 86 are 82, 29 found; distant has none.
- **FAR counted unrecorded reports as true.** The nine markers that only such a report supports were left out of the false ones but not out of the total, contrary to what is said above. Without them the per-marker FAR is 0.67 for squall lines, not 0.66; 0.61 for weak and 0.29 for supercell tornadoes are unchanged. The per-track figure has the same fault, and cannot be corrected without the exports.
- **Thirteen intervals in results.md should not be there.** They rest on tornadoes from two to four days, under the five the rule needs, because days with no such tornado were counted too. They are the POD intervals of: severe by type (qlcs, unlabelled), by rating (EF0, EF1) and at 30-60 and 60-100 km; qlcs of type supercell and rating EFU; supercell rated EF3 and at 0-30 km; distant of type mixed and rated EF2; weak of type mixed. FAR intervals may have the same fault. None of the table above rests on so few, except perhaps the FAR of the severe row.
- **Windows with no radar data were left out of POD** without saying what they could have changed. The next set gives POD with their tornadoes missed and found.
- **The lead medians are of found tornadoes only,** as said above. Quote "warned N minutes", which counts the missed ones.

`check_frozen` now stops, as it should: `celltrack.rs` has since gained storm outlines, though the cells it returns are the same. These windows cannot be run again as the frozen test.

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
