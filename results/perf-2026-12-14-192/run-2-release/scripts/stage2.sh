#!/bin/bash
# after the billion-state comparison: RY (R with the way of releasing chosen from the environment), built, then
# tried on LeanRefineProbe every way: off; from the search thread, forced (R) or not; from each worker as it ends
# a level, forced or not; at most once in 200 or 1000 ms (0 = every level)
source ~/.cargo/env; cd /data
while pgrep -f "ab192.py 1 big" > /dev/null; do sleep 1; done
for p in $(pgrep -x vmstat); do kill $p; done
echo "BIG1 DONE $(date -u +%T)" >> out/big1.out
rm -rf src/RY; tar xzf RY.tgz -C src; ( cd src/RY && cargo build --release -q > /data/build-RY.log 2>&1 )
BUILD=$(python3 -c "
from models import SPECS
print(','.join(f'RY:{m[2]}' for m in SPECS if m[3] in ('strict', 'big')))") python3 build.py 9 > out/build-RY.out 2>&1
export BIN_OFF=RY BIN_MF200=RY BIN_MF1000=RY BIN_MS0=RY BIN_MS200=RY BIN_WF200=RY BIN_WF1000=RY BIN_WS0=RY
export ENV_OFF="TLAMC_RELEASE=off" ENV_MF200="TLAMC_RELEASE=main-force TLAMC_RELEASE_MS=200" ENV_MF1000="TLAMC_RELEASE=main-force TLAMC_RELEASE_MS=1000"
export ENV_MS0="TLAMC_RELEASE=main-soft TLAMC_RELEASE_MS=0" ENV_MS200="TLAMC_RELEASE=main-soft TLAMC_RELEASE_MS=200"
export ENV_WF200="TLAMC_RELEASE=workers-force TLAMC_RELEASE_MS=200" ENV_WF1000="TLAMC_RELEASE=workers-force TLAMC_RELEASE_MS=1000" ENV_WS0="TLAMC_RELEASE=workers-soft TLAMC_RELEASE_MS=0"
SIDES=OFF,MF200,MF1000,MS0,MS200,WF200,WF1000,WS0 OUT=/data/out-sweep python3 ab192.py 3 strict '^LeanRefineProbe$' > out/sweep-raw.out 2>&1
python3 summ.py OFF out-sweep/runs.jsonl > out/sweep.out 2>&1
echo "release calls and their time, per run:" >> out/sweep.out
for f in out-sweep/logs/*.log; do printf "%s  " "$(basename $f | cut -d- -f2,3)"; grep "^release:" $f | awk '{s += $2; if ($2 > m) m = $2} END {printf "%d calls, %.0f ms in all, longest %.1f ms\n", NR, s, m}'; done | sort >> out/sweep.out
echo "SWEEP DONE $(date -u +%T)" >> out/sweep.out
