#!/bin/bash
# M = main 90cb4b0; P = 4aad2dd (main + the four perf commits); R = P + the release of memory between levels
# (the working tree of 2026-12-14, tree commit 7d7f509); RX = R with the interval from TLAMC_RELEASE_MS, each call timed
cd /data
until [ -f /data/SETUP-DONE ]; do sleep 2; done
one() { rm -rf /data/md; ( cd /data/flint/lean/formal && "$@" ); rm -rf /data/md; }
REFINE="-workers 192 -checkpoint 0 -metadir /data/md -config LeanRefineProbe.cfg LeanRefine.tla"
# 1. LeanRefineProbe: peak memory and time
SIDES=P,R OUT=/data/out-refine python3 ab192.py 5 strict '^LeanRefineProbe$' > out/refine.out 2>&1
SIDES=M,R OUT=/data/out-refine python3 ab192.py 3 strict '^LeanRefineProbe$' >> out/refine.out 2>&1
for s in M P R; do MIMALLOC_SHOW_STATS=1 one /data/ab/$s/fbin/LeanRefineProbe $REFINE > out/mistats-$s.txt 2>&1; done
TLAMC_LEVEL_PROFILE=1 one /data/ab/RX/fbin/LeanRefineProbe $REFINE > out/rx-refine.txt 2>&1
echo "REFINE DONE $(date -u +%T)" >> out/refine.out
# 2. the billion-state model: R, then P
vmstat -t 5 > out/vmstat-big1.txt 2>&1 & VM=$!
SIDES=R,P STRICT_HARD=2100 EXTRA="-queue-mem 450000" MIMALLOC_SHOW_STATS=1 OUT=/data/out-big1 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big1.out 2>&1
kill $VM
echo "BIG1 DONE $(date -u +%T)" >> out/big1.out
# 3. the 19 models that run to the end, three sides alternated
SIDES=M,R,P OUT=/data/out-19 python3 ab192.py 3 strict > out/ab19.out 2>&1
python3 summ.py R out-19/runs.jsonl > out/ab19-summary.out 2>&1
echo "AB19 DONE $(date -u +%T)" >> out/ab19.out
# 4. the billion-state model again, the other way round: P, then R
vmstat -t 5 > out/vmstat-big2.txt 2>&1 & VM=$!
SIDES=P,R STRICT_HARD=2100 EXTRA="-queue-mem 450000" MIMALLOC_SHOW_STATS=1 OUT=/data/out-big2 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big2.out 2>&1
kill $VM
echo "BIG2 DONE $(date -u +%T)" >> out/big2.out
