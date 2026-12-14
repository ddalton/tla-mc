#!/bin/bash
# after the queue: L3 = the lock-free set with a doubled table's old pages given back at once
source ~/.cargo/env; cd /data
until grep -q "ALL DONE" out/follow.out 2>/dev/null; do sleep 1; done
tar xzf L3.tgz -C src
( cd src/L3 && cargo build --release -q > /data/build-L3.log 2>&1 ) || { echo "L3 BUILD FAILED" > out/l3.out; tail -20 /data/build-L3.log >> out/l3.out; exit 1; }
SIDES=L3 python3 build.py 8 > out/build-L3.out 2>&1
echo "== main (A) against the lock-free set with the release (L3)" > out/l3.out
SIDES=A,L3 python3 ab192.py 3 strict >> out/l3.out 2>&1
echo "== the lock-free set without the release (L) against with it (L3), the two models whose memory rose" >> out/l3.out
SIDES=L,L3 python3 ab192.py 3 strict '^(FlintExtentsCommit|ForgeSyncCode)$' >> out/l3.out 2>&1
echo "L3 DONE $(date -u +%T)" >> out/l3.out
