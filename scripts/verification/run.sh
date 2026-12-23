#!/usr/bin/env bash
# Run the backtest with the app's shipped switches over corpus manifests, several at once:
#   scripts/verification/run.sh EXPORTS [JOBS] [MANIFEST...]     (default: 4 jobs, every manifest)
# Writes EXPORTS/<manifest>/ (what stratify.py reads) and EXPORTS/<manifest>.log. A manifest already
# exported is skipped, so an interrupted run can be restarted. Needs target/release/hookecho and the
# NEXRAD, IEM, NOAA DAT, sounding and HRRR archives. Volumes are cached in HOOKECHO_BACKTEST_CACHE
# (default target/backtest-cache), roughly 50 GB for the whole corpus.
# MANIFESTS is the directory the manifests are read from (default docs; retry.py writes its own).
set -euo pipefail
cd "$(dirname "$0")/../.."
out=$1
jobs=${2:-4}
shift; shift || true
[ $# -gt 0 ] || set -- $(ls docs/backtest-*.txt | sed 's|docs/backtest-||; s|\.txt$||')
mkdir -p "$out"
unset HOOKECHO_BACKTEST_EARLY_LIFT HOOKECHO_BACKTEST_DEBRIS_CUT HOOKECHO_LLSD_AZIMUTHAL_KM
export HOOKECHO_BACKTEST_HRRR=1 HOOKECHO_BACKTEST_SAILS=1 OUT=$out MANIFESTS=${MANIFESTS:-docs}
printf '%s\n' "$@" | xargs -P "$jobs" -I{} bash -c '
  [ -e "$OUT/{}/windows.json" ] && exit 0
  volumes=8
  # The lead-time windows open half an hour earlier, so they take twice the volumes.
  if [ "{}" = leadtime ]; then volumes=16; fi
  target/release/hookecho --headless-backtest-file "$MANIFESTS/backtest-{}.txt" "$volumes" \
    --export "$OUT/{}" > "$OUT/{}.log" 2>&1 || { echo "{}: failed, see $OUT/{}.log" >&2; exit 1; }'
