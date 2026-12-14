#!/bin/bash
# the sweep on LeanRefineProbe left one way of releasing that both lowers its memory and costs about 1%: every
# worker, as it ends a level, forced, at most once in 200 ms (W2) or 1000 ms (W10). The 19 models: main (M), the
# four perf commits (P) and those two, alternated, three rounds. Then the billion-state model: P again and main,
# then W2 and P a third time.
cd /data
export BIN_W2=RY BIN_W10=RY ENV_W2="TLAMC_RELEASE=workers-force TLAMC_RELEASE_MS=200" ENV_W10="TLAMC_RELEASE=workers-force TLAMC_RELEASE_MS=1000"
SIDES=M,P,W2,W10 OUT=/data/out-19 python3 ab192.py 3 strict > out/ab19.out 2>&1
( python3 summ.py M out-19/runs.jsonl; echo; python3 summ.py P out-19/runs.jsonl ) > out/ab19-summary.out 2>&1
echo "AB19 DONE $(date -u +%T)" >> out/ab19.out
vmstat -t 5 > out/vmstat-big2.txt 2>&1 & VM=$!
SIDES=P,M STRICT_HARD=2100 EXTRA="-queue-mem 450000" MIMALLOC_SHOW_STATS=1 OUT=/data/out-big2 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big2.out 2>&1
echo "BIG2 DONE $(date -u +%T)" >> out/big2.out
SIDES=W2,P STRICT_HARD=2100 EXTRA="-queue-mem 450000" MIMALLOC_SHOW_STATS=1 OUT=/data/out-big3 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big3.out 2>&1
kill $VM
echo "BIG3 DONE $(date -u +%T)" >> out/big3.out
