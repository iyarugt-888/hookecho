# Detector evidence at 838a07d

An audit of the shipped detector configuration against the verification corpus: 17 manifests, 761 windows, `docs/backtest-*.txt`. No detector threshold or logic was changed.

Every operating point, distance band and storm type is in [detector-evidence-tables.md](detector-evidence-tables.md), and with counts and interval methods in [detector-evidence.json](detector-evidence.json).

## Findings

1. **The shipped tornado marker has no held-out evidence in this corpus.** (Since 2026-12-25 it has some from 2026: [marker-holdout](marker-holdout/README.md).) Every manifest was consulted in choosing at least one of its rules. `detectionplan.md` says of the environment gate that no set was held out from its sweep. All marker figures below are development figures, and may be optimistic.
2. **The detectors behind it do have held-out evidence.** That covers the raw fusion score, the original Tornado ID, rotation, debris and hail.
3. **On random severe days, the marker's POD is 0.40, with an interval of 0.18 to 0.60.** The eight years hold only 73 tornado truths, too few to say more.
4. **Performance by storm type is not established.** The only held-out windows with a label are five stratiform ones, with no tornado or hail truth. The other types come from hand-picked development cases.
5. **Lead is short.** Median marker lead on the random samples is 3 to 5 minutes, and the corpus cannot measure more than 15.
6. **On random severe days the rotation (>= 0.5) and debris (>= 0.6) detectors matched none of the 73 tornado truths**, with 67 and 103 false detections.

## How to read the figures

- **Truth.** A storm report or a surveyed damage path, matched within 10 km and 15 minutes. A tornado both reported and surveyed counts more than once, so truths are not tornadoes.
- **FAR** counts detections, one per marker per scan. A detection is false when no report or path matches it; that does not prove there was no tornado.
- **CSI** is found truths / (truths + false detections), the backtest's own definition. It mixes truths and detections, so compare it only within this report.
- **False /h** is per radar-hour scanned. A gap between volumes counts for at most 15 minutes.
- **Lead** is over truths with a full 15 minutes of scanning before them; the tables also give it over all. Markers carry the time of their low-level pass and the other detectors that of the volume's start, up to about 4 minutes earlier, so the others' leads look better than they are beside the marker's.
- **Intervals** are 95%, from 1,000 bootstrap draws of whole convective days (12Z to 12Z). † marks a Wilson or exact Poisson interval, used where the value is 0 or 1; it ignores clustering, so it is too narrow. "(no CI)" means under five days hold any of what is measured.
- **Sampling designs are never pooled.** The tornado samples were drawn around known tornadoes, so their FAR and false alarm rate do not describe ordinary days.

## Held-out results

| Held out | Days | Hours | Truths | Detections | POD | FAR | CSI | False /h | Median lead, min (n) |
|---|---|---|---|---|---|---|---|---|---|
| fusion score >= 0.3, severe days | 207 | 162.3 | 71 | 229 | 0.11 [0.00, 0.26] | 0.96 [0.89, 1.00] | 0.03 [0.00, 0.07] | 1.36 [0.82, 1.95] | 8.5 (no CI) (8) |
| fusion score >= 0.3, tornadoes | 149 | 129.2 | 1049 | 762 | 0.24 [0.18, 0.29] | 0.54 [0.45, 0.64] | 0.17 [0.13, 0.21] | 3.20 [2.34, 4.17] | 5.0 [3.0, 7.0] (181) |
| fusion score >= 0.3, EF2+ tornadoes | 103 | 105.4 | 1413 | 912 | 0.35 [0.27, 0.42] | 0.29 [0.22, 0.37] | 0.29 [0.23, 0.36] | 2.55 [1.79, 3.40] | 4.0 [3.0, 7.0] (343) |
| fusion score >= 0.3, quiet days | 69 | 63.9 | 0 | 4 | — | 1.00 [0.51, 1.00]† | 0.00 [0.00, 0.49]† | 0.06 [0.00, 0.19] | — (0) |
| fusion score >= 0.6, severe days | 207 | 162.3 | 71 | 20 | 0.04 [0.00, 0.15] | 0.85 [0.55, 1.00] | 0.03 [0.00, 0.12] | 0.10 [0.04, 0.19] | 0.0 (no CI) (3) |
| fusion score >= 0.6, tornadoes | 149 | 129.2 | 1049 | 126 | 0.08 [0.04, 0.12] | 0.40 [0.24, 0.57] | 0.08 [0.04, 0.12] | 0.39 [0.17, 0.70] | 4.0 [0.0, 8.0] (67) |
| fusion score >= 0.6, EF2+ tornadoes | 103 | 105.4 | 1413 | 241 | 0.20 [0.14, 0.26] | 0.12 [0.04, 0.24] | 0.19 [0.13, 0.26] | 0.28 [0.08, 0.59] | 2.0 [0.0, 4.0] (187) |
| fusion score >= 0.6, quiet days | 69 | 63.9 | 0 | 1 | — | 1.00 [0.21, 1.00]† | 0.00 [0.00, 0.79]† | 0.02 [0.00, 0.05] | — (0) |
| original ID, any tier, severe days | 226 | 175.5 | 73 | 502 | 0.14 [0.04, 0.28] | 0.99 [0.98, 1.00] | 0.02 [0.00, 0.03] | 2.83 [2.25, 3.45] | 0.0 (no CI) (7) |
| original ID, any tier, tornadoes | 149 | 129.2 | 1049 | 732 | 0.23 [0.17, 0.28] | 0.79 [0.74, 0.84] | 0.15 [0.11, 0.19] | 4.49 [3.68, 5.40] | 4.5 [2.0, 6.0] (160) |
| original ID, any tier, EF2+ tornadoes | 103 | 105.4 | 1413 | 715 | 0.31 [0.26, 0.37] | 0.65 [0.58, 0.71] | 0.23 [0.19, 0.28] | 4.40 [3.35, 5.44] | 3.0 [2.0, 5.0] (304) |
| original ID, any tier, quiet days | 69 | 63.9 | 0 | 16 | — | 1.00 [0.81, 1.00]† | 0.00 [0.00, 0.19]† | 0.25 [0.08, 0.44] | — (0) |
| original ID, Likely+, severe days | 226 | 175.5 | 73 | 214 | 0.04 [0.00, 0.15] | 1.00 [0.98, 1.00] | 0.01 [0.00, 0.04] | 1.21 [0.90, 1.57] | -4.0 (no CI) (2) |
| original ID, Likely+, tornadoes | 149 | 129.2 | 1049 | 409 | 0.13 [0.08, 0.18] | 0.79 [0.73, 0.85] | 0.10 [0.06, 0.13] | 2.51 [1.97, 3.12] | 6.0 [4.0, 9.0] (87) |
| original ID, Likely+, EF2+ tornadoes | 103 | 105.4 | 1413 | 412 | 0.20 [0.15, 0.24] | 0.66 [0.57, 0.73] | 0.17 [0.13, 0.21] | 2.56 [1.89, 3.29] | 3.0 [1.0, 6.0] (188) |
| original ID, Likely+, quiet days | 69 | 63.9 | 0 | 6 | — | 1.00 [0.61, 1.00]† | 0.00 [0.00, 0.39]† | 0.09 [0.02, 0.21] | — (0) |
| rotation >= 0.5, severe days | 226 | 175.5 | 73 | 67 | 0.00 [0.00, 0.05]† | 1.00 [0.95, 1.00]† | 0.00 [0.00, 0.03]† | 0.38 [0.22, 0.58] | — (0) |
| rotation >= 0.5, tornadoes | 149 | 129.2 | 1049 | 76 | 0.05 [0.02, 0.09] | 0.62 [0.45, 0.80] | 0.05 [0.01, 0.08] | 0.36 [0.21, 0.54] | 4.0 [0.0, 5.0] (36) |
| rotation >= 0.5, EF2+ tornadoes | 103 | 105.4 | 1413 | 117 | 0.09 [0.06, 0.13] | 0.42 [0.27, 0.56] | 0.09 [0.06, 0.13] | 0.46 [0.25, 0.73] | 4.0 [2.0, 7.0] (96) |
| rotation >= 0.5, quiet days | 69 | 63.9 | 0 | 2 | — | 1.00 [0.34, 1.00]† | 0.00 [0.00, 0.66]† | 0.03 [0.00, 0.08] | — (0) |
| debris >= 0.6, severe days | 226 | 175.5 | 73 | 103 | 0.00 [0.00, 0.05]† | 1.00 [0.96, 1.00]† | 0.00 [0.00, 0.02]† | 0.59 [0.39, 0.83] | — (0) |
| debris >= 0.6, tornadoes | 149 | 129.2 | 1049 | 195 | 0.09 [0.05, 0.14] | 0.76 [0.67, 0.85] | 0.08 [0.04, 0.12] | 1.15 [0.85, 1.56] | 2.0 [-3.0, 6.0] (64) |
| debris >= 0.6, EF2+ tornadoes | 103 | 105.4 | 1413 | 244 | 0.15 [0.11, 0.20] | 0.54 [0.43, 0.64] | 0.14 [0.10, 0.18] | 1.24 [0.79, 1.78] | 3.0 [0.0, 5.0] (143) |
| debris >= 0.6, quiet days | 69 | 63.9 | 0 | 1 | — | 1.00 [0.21, 1.00]† | 0.00 [0.00, 0.79]† | 0.02 [0.00, 0.05] | — (0) |
| hail POSH >= 0.5, severe days | 218 | 168.7 | 332 | 1795 | 0.64 [0.56, 0.71] | 0.83 [0.76, 0.87] | 0.12 [0.08, 0.16] | 8.79 [5.93, 12.13] | 12.0 [11.0, 12.0] (155) |
| hail POSH >= 0.5, tornadoes | 134 | 113.1 | 348 | 1256 | 0.44 [0.33, 0.56] | 0.87 [0.82, 0.90] | 0.11 [0.07, 0.16] | 9.61 [7.02, 12.76] | 11.0 [10.0, 12.0] (113) |
| hail POSH >= 0.5, EF2+ tornadoes | 95 | 96.8 | 485 | 1244 | 0.37 [0.30, 0.49] | 0.85 [0.81, 0.88] | 0.12 [0.08, 0.15] | 10.88 [7.90, 14.35] | 11.0 [9.0, 12.0] (103) |
| hail POSH >= 0.5, quiet days | 68 | 63.4 | 2 | 16 | 0.50 (no CI) | 0.94 (no CI) | 0.06 (no CI) | 0.24 [0.02, 0.60] | 6.0 (no CI) (1) |

By distance, for the raw fusion score on the tornado samples. Bands use a truth's own range for POD, and a detection's own range for FAR.

| Fusion score >= 0.3, held out | Days | Hours | Truths | Detections | POD | FAR | CSI | False /h | Median lead, min (n) |
|---|---|---|---|---|---|---|---|---|---|
| 0-30 km, tornadoes | 149 | 129.2 | 135 | 63 | 0.21 [0.11, 0.30] | 0.35 [0.17, 0.59] | 0.18 [0.09, 0.26] | 0.17 [0.07, 0.29] | 2.0 [-1.0, 8.0] (21) |
| 30-60 km, tornadoes | 149 | 129.2 | 264 | 174 | 0.33 [0.22, 0.45] | 0.53 [0.40, 0.70] | 0.25 [0.15, 0.34] | 0.72 [0.45, 1.05] | 3.0 [2.0, 5.0] (64) |
| 60-100 km, tornadoes | 149 | 129.2 | 319 | 392 | 0.27 [0.18, 0.37] | 0.61 [0.49, 0.74] | 0.16 [0.10, 0.21] | 1.86 [1.22, 2.55] | 6.0 [3.5, 9.0] (65) |
| 100-150 km, tornadoes | 149 | 129.2 | 290 | 133 | 0.15 [0.06, 0.25] | 0.44 [0.26, 0.72] | 0.12 [0.05, 0.21] | 0.46 [0.25, 0.68] | 9.0 [2.0, 12.0] (31) |
| 150+ km, tornadoes | 149 | 129.2 | 41 | 0 | 0.00 [0.00, 0.09]† | — | 0.00 [0.00, 0.09]† | 0.00 [0.00, 0.03]† | — (0) |
| 0-30 km, EF2+ tornadoes | 103 | 105.4 | 212 | 80 | 0.47 [0.29, 0.62] | 0.14 [0.05, 0.31] | 0.44 [0.28, 0.59] | 0.10 [0.04, 0.21] | 2.0 [-1.5, 5.5] (67) |
| 30-60 km, EF2+ tornadoes | 103 | 105.4 | 278 | 253 | 0.46 [0.32, 0.58] | 0.25 [0.15, 0.38] | 0.38 [0.26, 0.49] | 0.61 [0.34, 0.92] | 7.0 [3.0, 10.0] (96) |
| 60-100 km, EF2+ tornadoes | 103 | 105.4 | 483 | 414 | 0.40 [0.30, 0.49] | 0.34 [0.24, 0.47] | 0.31 [0.23, 0.39] | 1.34 [0.83, 1.99] | 4.0 [2.0, 8.0] (140) |
| 100-150 km, EF2+ tornadoes | 103 | 105.4 | 401 | 165 | 0.17 [0.10, 0.27] | 0.32 [0.16, 0.54] | 0.15 [0.09, 0.24] | 0.50 [0.22, 0.92] | 4.0 [0.0, 7.0] (40) |
| 150+ km, EF2+ tornadoes | 103 | 105.4 | 39 | 0 | 0.03 [0.00, 0.14] | — | 0.03 [0.00, 0.14] | 0.00 [0.00, 0.03]† | — (0) |

By storm type: the five labelled held-out windows are stratiform and have no truths, so only false alarms can be read from them. They cover 4.0 hours on 3 days, too few for an interval.

## Development results: the shipped marker

| Development | Days | Hours | Truths | Detections | POD | FAR | CSI | False /h | Median lead, min (n) |
|---|---|---|---|---|---|---|---|---|---|
| marker, any tier, severe days | 226 | 175.5 | 73 | 132 | 0.40 [0.18, 0.60] | 0.69 [0.46, 0.90] | 0.18 [0.07, 0.29] | 0.52 [0.27, 0.86] | 5.0 [-4.0, 6.0] (23) |
| marker, any tier, tornadoes | 149 | 129.2 | 1049 | 1199 | 0.34 [0.27, 0.41] | 0.55 [0.46, 0.64] | 0.21 [0.16, 0.25] | 5.10 [3.65, 6.74] | 3.0 [2.0, 5.0] (261) |
| marker, any tier, EF2+ tornadoes | 103 | 105.4 | 1413 | 1549 | 0.47 [0.39, 0.55] | 0.29 [0.22, 0.37] | 0.36 [0.30, 0.42] | 4.23 [3.08, 5.43] | 4.0 [3.0, 6.0] (475) |
| marker, any tier, quiet days | 69 | 63.9 | 0 | 0 | — | — | — | 0.00 [0.00, 0.06]† | — (0) |
| marker, any tier, hand-picked | 60 | 49.8 | 493 | 676 | 0.43 [0.30, 0.56] | 0.33 [0.24, 0.44] | 0.29 [0.21, 0.38] | 4.43 [2.88, 6.11] | 5.5 [2.0, 7.0] (120) |
| marker, Likely+, severe days | 226 | 175.5 | 73 | 6 | 0.03 [0.00, 0.10] | 0.17 (no CI) | 0.03 [0.00, 0.10] | 0.01 [0.00, 0.02] | -2.0 (no CI) (2) |
| marker, Likely+, tornadoes | 149 | 129.2 | 1049 | 111 | 0.08 [0.04, 0.13] | 0.24 [0.06, 0.47] | 0.08 [0.04, 0.13] | 0.21 [0.04, 0.47] | 0.0 [-3.5, 3.0] (73) |
| marker, Likely+, EF2+ tornadoes | 103 | 105.4 | 1413 | 273 | 0.17 [0.11, 0.23] | 0.09 [0.00, 0.22] | 0.16 [0.11, 0.23] | 0.23 [0.01, 0.62] | 2.5 [-2.0, 7.0] (146) |
| marker, Likely+, quiet days | 69 | 63.9 | 0 | 0 | — | — | — | 0.00 [0.00, 0.06]† | — (0) |
| marker, Likely+, hand-picked | 60 | 49.8 | 493 | 136 | 0.16 [0.10, 0.24] | 0.11 [0.01, 0.26] | 0.16 [0.09, 0.23] | 0.30 [0.02, 0.70] | 1.0 [-1.0, 5.0] (52) |

By distance:

| Marker, development | Days | Hours | Truths | Detections | POD | FAR | CSI | False /h | Median lead, min (n) |
|---|---|---|---|---|---|---|---|---|---|
| 0-30 km, severe days | 226 | 175.5 | 7 | 7 | 0.71 (no CI) | 0.14 (no CI) | 0.62 (no CI) | 0.01 [0.00, 0.02] | 5.0 (no CI) (5) |
| 30-60 km, severe days | 226 | 175.5 | 5 | 13 | 0.80 (no CI) | 0.85 [0.40, 1.00] | 0.25 [0.00, 0.67] | 0.06 [0.01, 0.13] | 4.5 (no CI) (4) |
| 60-100 km, severe days | 226 | 175.5 | 31 | 75 | 0.52 [0.20, 0.82] | 0.64 [0.36, 0.92] | 0.20 [0.05, 0.37] | 0.27 [0.12, 0.45] | -1.0 (no CI) (11) |
| 100-150 km, severe days | 226 | 175.5 | 29 | 37 | 0.14 [0.00, 0.36] | 0.84 [0.40, 1.00] | 0.07 [0.00, 0.22] | 0.18 [0.03, 0.44] | 5.0 (no CI) (3) |
| 150+ km, severe days | 226 | 175.5 | 1 | 0 | 0.00 [0.00, 0.79]† | — | 0.00 [0.00, 0.79]† | 0.00 [0.00, 0.02]† | — (0) |
| 0-30 km, tornadoes | 149 | 129.2 | 135 | 94 | 0.39 [0.26, 0.52] | 0.27 [0.12, 0.49] | 0.33 [0.22, 0.43] | 0.19 [0.07, 0.33] | 2.0 [-1.0, 4.0] (38) |
| 30-60 km, tornadoes | 149 | 129.2 | 264 | 214 | 0.42 [0.29, 0.56] | 0.36 [0.23, 0.50] | 0.33 [0.22, 0.43] | 0.60 [0.34, 0.90] | 1.5 [0.0, 4.0] (78) |
| 60-100 km, tornadoes | 149 | 129.2 | 319 | 716 | 0.39 [0.30, 0.49] | 0.67 [0.55, 0.76] | 0.16 [0.11, 0.21] | 3.70 [2.44, 5.19] | 4.0 [2.0, 7.0] (99) |
| 100-150 km, tornadoes | 149 | 129.2 | 290 | 175 | 0.22 [0.10, 0.34] | 0.45 [0.28, 0.64] | 0.17 [0.08, 0.28] | 0.61 [0.35, 0.90] | 6.5 [1.0, 9.0] (46) |
| 150+ km, tornadoes | 149 | 129.2 | 41 | 0 | 0.00 [0.00, 0.09]† | — | 0.00 [0.00, 0.09]† | 0.00 [0.00, 0.03]† | — (0) |
| 0-30 km, EF2+ tornadoes | 103 | 105.4 | 212 | 153 | 0.61 [0.44, 0.74] | 0.06 [0.02, 0.15] | 0.59 [0.42, 0.71] | 0.09 [0.02, 0.17] | 2.0 [-1.0, 6.0] (95) |
| 30-60 km, EF2+ tornadoes | 103 | 105.4 | 278 | 374 | 0.57 [0.43, 0.69] | 0.27 [0.17, 0.38] | 0.42 [0.30, 0.54] | 0.96 [0.57, 1.45] | 6.0 [3.0, 11.0] (117) |
| 60-100 km, EF2+ tornadoes | 103 | 105.4 | 483 | 783 | 0.53 [0.41, 0.64] | 0.36 [0.27, 0.47] | 0.33 [0.26, 0.40] | 2.69 [1.82, 3.68] | 5.0 [2.0, 7.5] (175) |
| 100-150 km, EF2+ tornadoes | 103 | 105.4 | 401 | 237 | 0.31 [0.21, 0.43] | 0.22 [0.13, 0.37] | 0.27 [0.19, 0.38] | 0.49 [0.28, 0.75] | 3.0 [1.0, 5.0] (88) |
| 150+ km, EF2+ tornadoes | 103 | 105.4 | 39 | 2 | 0.03 [0.00, 0.14] | 0.00 [0.00, 0.66]† | 0.03 [0.00, 0.14] | 0.00 [0.00, 0.03]† | — (0) |

By storm type, on the hand-picked cases. False alarms take the type of their window.

| Marker, hand-picked, development | Days | Hours | Truths | Detections | POD | FAR | CSI | False /h | Median lead, min (n) |
|---|---|---|---|---|---|---|---|---|---|
| supercell | 28 | 21.2 | 125 | 313 | 0.77 [0.67, 0.86] | 0.40 [0.24, 0.59] | 0.38 [0.24, 0.54] | 5.89 [3.21, 8.91] | 6.0 [5.0, 7.0] (40) |
| line | 22 | 16.5 | 264 | 155 | 0.19 [0.08, 0.35] | 0.39 [0.25, 0.49] | 0.16 [0.06, 0.28] | 3.63 [1.23, 6.68] | 5.0 [-1.0, 11.0] (33) |
| tropical | 6 | 5.4 | 66 | 177 | 0.64 [0.44, 0.89] | 0.14 [0.12, 0.17] | 0.46 [0.35, 0.57] | 4.60 [2.51, 6.85] | 7.0 [2.0, 11.0] (31) |
| mixed | 1 | 0.9 | 19 | 9 | 0.42 (no CI) | 0.22 (no CI) | 0.38 (no CI) | 2.18 (no CI) | 1.0 (no CI) (7) |
| no_storm | 3 | 3.8 | 0 | 0 | — | — | — | 0.00 [0.00, 0.98]† | — (0) |
| unlabelled | 2 | 1.9 | 19 | 22 | 0.68 (no CI) | 0.41 (no CI) | 0.46 (no CI) | 4.62 (no CI) | 2.0 (no CI) (9) |

## Configuration audit

- **Backtest defaults are not the app's settings.** The app gates on the HRRR environment and reads every low-level pass; the backtest does neither unless `HOOKECHO_BACKTEST_HRRR=1` and `HOOKECHO_BACKTEST_SAILS=1` are set. `run.sh` sets both, and `stratify.py` flags exports made otherwise.
- **How the split is decided.** `scripts/verification/provenance.json` lists 19 shipped rules with their exact source text and the manifests consulted for each. A test fails if a listed value changes without its provenance. The assignments are my reading of `detectionplan.md` and the source comments.
- **Held-out manifests.** For the original ID, rotation, debris and hail: all but `events` and `leadtime`. For the fusion score: also not `sample-2023`, which prompted its debris rule.
- **Held out from tuning is not unseen.** Rejected changes, such as fusion refits, were also measured on these sets. 55 held-out windows (59 for the fusion score) share a date, though not a radar, with a development window.
- **A stale comment.** The one on `DEFAULT_ROTATION_ONLY_POSSIBLE` in `settings.rs` says 2018, 2020 and 2025 were held out from every rule's tuning. Later rules used them. Not edited, as out of scope.
- **Overlapping windows.** 11 windows overlap another of the same radar and design. They are dropped so that nothing counts twice.

## Agreement with earlier figures

Checked with the existing `scripts/fusion/markers.py` on the first full run, against the `v6` figures in `detectionplan.md`:

- Random years: marker POD 0.40 and 0.38 false episodes per hour, both the same.
- Tornado samples, in the order `tornadoes`, `tornadoes-ef2`, `tornadoes-2013`, `tornadoes-ef2b`: POD 0.34, 0.45, 0.34, 0.53 against 0.34, 0.45, 0.33, 0.53.
- **Unexplained:** false episodes per hour on those samples were 2.84, 2.28, 3.15, 2.17 against 3.24, 2.62, 3.09, 1.78. `detectionplan.md` does not name the order, so this pairing is an assumption. The `v6` exports are not in the repository, so the difference cannot be traced.

`markers.py` counts the original ID as likely at score >= 0.6. The app's own tier also includes debris signatures below that. The tables give both.

## Missing truth and inputs

| Gap | Amount |
|---|---|
| Windows never scored: the archive has no volumes (6 are KLIX) | 10 of 761 |
| Scored windows with no tornado report or path | 361 of 751 |
| Scored windows with no hail report | 455 of 751 |
| Windows with tornado reports but no surveyed path | 96 |
| Failed damage-survey queries | 0 |
| Tornado reports in a gap between scans, not scored | 42 (all in `events` and `leadtime`, which share cases) |
| Windows with no sounding, so left out of hail | 48 |
| Windows with fewer volumes decoded than asked | 55 |
| HRRR hours found | 1,177 of 1,272 |
| Windows with no dual-polarization data, left out of debris | 1 |
| Windows with no storm type | 665 of 751 |

- An empty survey result does not mean no tornado. Surveys are sparse for weak tornadoes and in the early years.
- Surveyed paths, unlike reports, are not filtered for having a scan near their time, so some count as missed when the radar was not scanning.
- 12 of the 48 missing soundings were still a busy server or a dropped connection on the last try. The rest are errors that repeated, or a sounding that does not reach the needed level.

## Remaining evidence gaps

1. **Held-out evidence for the marker.** It needs a fresh random draw that excludes every radar-day already in the corpus, scored once with the rules frozen. None was drawn here, because the task was the existing corpus.
2. **Storm types for the random samples.** All 665 unlabelled windows need a label from a documented source. 20 supercell labels were assigned from general knowledge, with no citation (`published` in `storm_types.csv`), and need checking.
3. **More tornadoes on ordinary days.** 73 truths leave the marker's POD uncertain by about 0.2 either way.
4. **Lead beyond 15 minutes.** It needs a longer matching window and windows that open earlier.
5. **Per-storm types and one truth per tornado.** Both need reports, paths and storms joined into events.
6. **The false-episode difference from `v6`,** above.

## Reproducing

```sh
# Linux build packages: libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libxcb1-dev libgtk-3-dev
cargo build --release -p hookecho

# Every manifest with the app's switches: 8 volumes a window, 16 for leadtime. About 3 hours on 4 cores.
scripts/verification/run.sh target/verification 4

# Rerun only windows whose downloads failed. Done twice here, the second time into
# target/verification-retry2 with 2 jobs.
python3 scripts/verification/retry.py pick target/verification target/verification-retry
MANIFESTS=target/verification-retry/manifests scripts/verification/run.sh \
  target/verification-retry/exports 4 $(cat target/verification-retry/names)
python3 scripts/verification/retry.py splice target/verification target/verification-retry

# The tables and JSON
python3 scripts/verification/stratify.py $(ls -d target/verification/*/) \
  --json docs/verification/detector-evidence.json \
  --markdown docs/verification/detector-evidence-tables.md

# Tests
python3 -m unittest discover -s scripts/verification
python3 scripts/corpus/test_provision.py
cargo test -p wxdata --lib det
cargo test --workspace --no-fail-fast
```

The full run passed its time limit once and was restarted; finished manifests were skipped. A rerun was accepted only if no input got worse and one got better, regardless of the detections: the first pass accepted 97 of 171, the second 22 of 75. The archives are live services, so a rerun may recover different inputs. The aggregation itself is deterministic: the same exports give the same bytes in any order.

## Tests

- 31 verification tests and 11 corpus tests pass. CI does not run the verification tests; the workflow was left alone as out of scope.
- `cargo test --workspace`: two tests fail, and both already would at 838a07d, since the files they complain about are unchanged:
  - `wasm_clock`: 10 uses of `std::time::Instant::now` in `open_volume.rs`.
  - `jni_name_tests`: it reports `nativeForecast` as having no Rust export. The export exists, but its `<'l>` defeats the test's text match.
