# The shipped tornado marker on events it had never seen

Protocol, windows and results: [docs/verification/marker-holdout](../../verification/marker-holdout/README.md).
Tables: [results.md](../../verification/marker-holdout/results.md).

| | Before | After |
| --- | --- | --- |
| Held-out evidence for the marker | none: every window had been read while choosing a rule | 271 windows, 261 radar-hours, 411 tornadoes, January to August 2026 |
| Storm types | five stratiform windows without a tornado | squall-line, supercell, quiet, severe without a tornado, distant and weak, each drawn and reported apart |

Order of work: protocol, windows and digests of the detector sources committed (37be110), then one
run, then the score. Detector sources and thresholds are unchanged from the base, `19c9f48f`.

## Commands

```text
python3 scripts/fusion/stormevents.py fetch 2026
cargo build --release -p hookecho
python3 scripts/verification/holdout.py run target/holdout 4      # about 85 minutes here
python3 scripts/verification/holdout.py retry target/holdout
python3 scripts/verification/holdout.py score target/holdout
python3 -m unittest discover -s scripts/verification -p "test_*.py"
```

`run`, `retry` and `score` refuse to go on when a detector source, the protocol or the windows differ
from the frozen digests.

## Not claimed

- That the marker is better or worse than another program's. None was run.
- Anything about September to December, or about storms outside the drawn designs.
- That these windows can be used again: a rule chosen after reading them makes them development data.
