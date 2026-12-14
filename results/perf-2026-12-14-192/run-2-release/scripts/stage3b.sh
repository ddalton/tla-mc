#!/bin/bash
# takes over from stage3.sh once its 19-model comparison ends: 0.4.2's code (A = bb430ff) is built as well, for the
# whole improvement since that release. Then the billion-state model on P again and on main; the 19 models on A
# and P; the billion-state model on A and on W2 (each worker releasing as it ends a level, at most once in 200 ms)
source ~/.cargo/env; cd /data
while pgrep -f "ab192.py 3 strict" > /dev/null; do sleep 1; done
( python3 summ.py M out-19/runs.jsonl; echo; python3 summ.py P out-19/runs.jsonl ) > out/ab19-summary.out 2>&1
echo "AB19 DONE $(date -u +%T)" >> out/ab19.out
rm -rf src/A; tar xzf A.tgz -C src; ( cd src/A && cargo build --release -q > /data/build-A.log 2>&1 )
BUILD=$(python3 -c "
from models import SPECS
print(','.join(f'A:{m[2]}' for m in SPECS if m[3] in ('strict', 'big')))") python3 build.py 9 > out/build-A.out 2>&1
vmstat -t 5 > out/vmstat-big2.txt 2>&1 & VM=$!
SIDES=P,M STRICT_HARD=2100 EXTRA="-queue-mem 450000" MIMALLOC_SHOW_STATS=1 OUT=/data/out-big2 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big2.out 2>&1
echo "BIG2 DONE $(date -u +%T)" >> out/big2.out
SIDES=A,P OUT=/data/out-19a python3 ab192.py 3 strict > out/ab19a.out 2>&1
python3 summ.py A out-19a/runs.jsonl > out/ab19a-summary.out 2>&1
echo "AB19A DONE $(date -u +%T)" >> out/ab19a.out
export BIN_W2=RY ENV_W2="TLAMC_RELEASE=workers-force TLAMC_RELEASE_MS=200"
SIDES=A,W2 STRICT_HARD=2100 EXTRA="-queue-mem 450000" MIMALLOC_SHOW_STATS=1 OUT=/data/out-big3 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big3.out 2>&1
kill $VM
echo "BIG3 DONE $(date -u +%T)" >> out/big3.out
