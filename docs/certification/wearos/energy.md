# Watch energy: how it is measured

**No watch has been measured yet.** `scripts/watch-energy/energy.py` is the way to do it, and only
its workings have been checked, against a pretend adb whose output is written by hand in Android's
layout. There is no battery verdict here.

    cd scripts/watch-energy
    python3 -m unittest test_energy          # the script itself, no watch
    python3 energy.py selftest               # both arms through the pretend adb; invented numbers
    python3 energy.py scenarios              # what each run does and what its baseline is
    python3 energy.py run --scenario idle --arm baseline --minutes 1440 --out a1.json
    python3 energy.py run --scenario idle --arm enabled  --minutes 1440 --out b1.json
    python3 energy.py compare a1.json b1.json

| | read from |
|---|---|
| charge used | `dumpsys battery`: the gauge's µAh where the watch gives them, and percent |
| heat | the battery's temperature, and rises of `dumpsys thermalservice`'s status |
| bytes, alarms, jobs, wakelocks | this app's rows of `dumpsys batterystats --checkin` |
| wakeups and screen time | the whole watch's rows of the same |
| fixes | `dumpsys location`, where it lists them by app |
| missed updates | windows of one refresh interval in which WorkManager logged no `RefreshWorker` success |

## Rules it keeps

- Off the charger from start to end, on adb over Wi-Fi. A run on power, or in which the build or a
  setting changed, is not written.
- Two arms are compared only with the same watch, system, build, brightness, always-on, font, saver,
  length and sampling. `--allow-build-change` is for an earlier build against a later one.
- What a watch does not give is "not given", never 0. Three runs an arm, or the output says that the
  spread is unknown. Less than 24 h is not scaled to a day.
- adb over Wi-Fi keeps the radio up and each look wakes the watch, in both arms alike. `--sample 0`
  looks only at the end and then says little about heat.
- `run` clears the watch's battery statistics. The files hold no serial number, place, network or
  other app.

A success after two retries may be the refresh giving up, so it is listed as uncertain and not
counted as an update. Missed updates are of the scheduled refresh, not of a warning's own delay.
The phone may carry bytes for the watch that Android counts under Google Play services.
