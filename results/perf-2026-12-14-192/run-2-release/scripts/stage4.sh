#!/bin/bash
# takes over from stage3b.sh during its 19-model comparison of A and P: the last billion-state comparison is 0.4.2
# (A) and the four commits a third time (P), not the release setting W2, which the 19 models ruled out
cd /data
while pgrep -f "ab192.py 3 strict" > /dev/null; do sleep 1; done
python3 summ.py A out-19a/runs.jsonl > out/ab19a-summary.out 2>&1
echo "AB19A DONE $(date -u +%T)" >> out/ab19a.out
SIDES=A,P STRICT_HARD=2100 EXTRA="-queue-mem 450000" MIMALLOC_SHOW_STATS=1 OUT=/data/out-big3 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big3.out 2>&1
for p in $(pgrep -x vmstat); do kill $p; done
echo "BIG3 DONE $(date -u +%T)" >> out/big3.out
