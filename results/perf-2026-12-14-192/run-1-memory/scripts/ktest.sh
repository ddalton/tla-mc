#!/bin/bash
# K = commits 1-4 of #22 and a worker's free pages released as it finishes a level (no commit 5)
source ~/.cargo/env; cd /data
until grep -q "ABANDON DONE" out/abandon.out 2>/dev/null; do sleep 2; done
rm -rf src/K; tar xzf K.tgz -C src; ( cd src/K && cargo build --release -q > /data/build-K.log 2>&1 )
BUILD=K:LeanRefineProbe,K:LeanP1Size3L3W3 python3 build.py 96 > out/build-K.out 2>&1
SIDES=M,K OUT=/data/out-k python3 ab192.py 3 strict '^LeanRefineProbe$' > out/k.out 2>&1
SIDES=K,M STRICT_HARD=2100 EXTRA="-queue-mem 450000" OUT=/data/out-k python3 ab192.py 1 big '^LeanP1Size3L3W3$' >> out/k.out 2>&1
echo "K DONE $(date -u +%T)" >> out/k.out
