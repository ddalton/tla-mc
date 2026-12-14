#!/bin/bash
# after the memory tests: the billion-state model on main without #22 (M), then the all-fixes build (F) again,
# with vmstat every 5 s beside each, to see which change has the slow even levels (26, 28, 30)
source ~/.cargo/env; cd /data
until grep -q "MEM DONE" out/mem-bisect.out 2>/dev/null; do sleep 2; done
BUILD=M:LeanP1Size3L3W3 python3 build.py 64 > out/build-M-big.out 2>&1
vmstat -t 5 > out/vmstat-M.txt 2>&1 & VM=$!
SIDES=M,F STRICT_HARD=2100 EXTRA="-queue-mem 450000" OUT=/data/out-big2 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big2.out 2>&1
kill $VM
echo "BIG2 DONE $(date -u +%T)" >> out/big2.out
