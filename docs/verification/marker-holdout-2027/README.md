# The next independent test of the tornado marker

Design only. Nothing here has been drawn, run or scored, and no figure below is a result. It was written on 2026-12-29, before any of its events had happened: they are those of the calendar year 2027.

The first holdout, [marker-holdout](../marker-holdout/README.md), has been read. It cannot test the marker again, and it must not be used to choose a rule.

## Frozen now

`design.json` is the whole of the draw's settings, held by its digest in `scripts/verification/test_holdout.py`. A change to it after the first 2027 event is a new design and has to say so.

| Design (stratum) | Windows | Drawn from |
|---|---|---|
| severe | 120 | radar-days with a tornado, hail or thunderstorm wind report within 150 km |
| quiet | 60 | radar-days with none |
| nontornadic | 90 | radar-days with five or more such reports and no tornado |
| qlcs | 90 | tornadoes whose NWS narrative names a line, bow or QLCS and no supercell |
| supercell | 90 | tornadoes whose narrative names a supercell and no line |
| distant | 60 | tornadoes 100-150 km from their nearest radar |
| weak | 90 | EF0, EF1 and unrated tornadoes within 100 km |

- **A whole year.** The first set ended in August, so it had no autumn or winter squall lines.
- **At most two windows a convective day in a design.** The days, not the storms, are the independent units. The first set put its 39 squall-line windows on 20 days.
- **Size.** If days vary as they did in the first set, a POD interval of 0.10 either way needs about 57 squall-line days, 76 supercell days, 59 distant days and 49 weak-tornado days. Squall-line tornadoes fell on 31 eligible days in the eight months of 2026, so 2027 may not hold enough. Then every eligible day is drawn and the interval is as wide as it is.
- Strata are never pooled. A design's figures hold for its own base rate only.

## Frozen at the draw

`holdout.py --design docs/verification/marker-holdout-2027 draw`, once, when NOAA Storm Events has published December 2027 and before any 2027 volume is run. It records the commit, a digest of every detector source file, the text of every rule, the switches and the windows. `run` and `score` refuse to go on if any has changed.

Until then a 2027 event that anyone looks at to change the detector must be named by date somewhere in the repository, such as in the test or note that used it. The draw leaves out every convective day the repository names.

## What is reported

For any tier and for Likely and up, each with a 95% interval from a bootstrap over convective days, and none where under five days hold any of what is measured:

1. **Detection probability.** Found / tornadoes watched, by stratum, storm type, rating and range. Distinct tornadoes are given beside tornado-radar pairs, since two radars may watch one tornado.
2. **False alarm ratio, twice.** Per marker (one a scan) and per track (one a storm followed). A long false track weighs once in the second and many times in the first. Markers on a report that the record does not have are in neither ratio, and are counted.
3. **False markers and false tracks an hour,** where a gap in the archive is not radar time.
4. **Lead, misses included.** The share of all tornadoes watched for N minutes beforehand whose track was already drawn N minutes before onset, N = 0 to 25. This is the lead figure to quote. The median lead of the tornadoes that were found is given only beside it, by Kaplan-Meier, with how many leads were cut short by the start of the window.
5. **Detection after onset** is the gap between POD and "warned 0 min". A marker up to 15 minutes after a tornado ended still counts toward POD, so POD alone is not warning.

The primary figures are POD, track FAR and warned 10 min, any tier, for `qlcs` and `supercell`, and false tracks an hour for `nontornadic` and `severe`. Everything else is descriptive. There is no pass mark: the test measures the marker, it does not license it as a warning.

## Missing data

- A window with no radar data is left out, listed with its reason, and never replaced. POD is also given with every tornado of such windows missed, then found. If the two ends differ by more than 0.10 the POD of that design is reported as a range.
- A dropped connection may be retried with the same program. Nothing else may.
- Windows short of volumes, without dual-polarization or without the HRRR hour are scored and counted.
- A tornado down only between two scans is counted apart, not as a miss.
- Tornadoes nobody reported make FAR too high by an unknown amount. Nothing in this design measures that.

## Storm type

NWS words alone left 45 of 59 distant and 61 of 86 weak tornadoes untyped the first time. Two people who know radar and have not seen the marker's output each label every tornado window `supercell`, `qlcs`, `mixed` or `other` from reflectivity and velocity only, before `score` is run. Their agreement (Cohen's kappa) is published, a third person settles differences, and results are given by both labels. This has no volunteers yet; without them only the NWS words are used, and that is said.

## Afterwards

Results go here once, whatever they say. Someone who did not write the detector should rerun `score` from the exports and get the same bytes. Reading them to choose a rule makes this set development data, and `provenance.json` then lists it so.
