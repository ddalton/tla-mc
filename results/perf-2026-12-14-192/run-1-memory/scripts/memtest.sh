#!/bin/bash
# after the billion-state runs: which perf commit adds LeanRefineProbe's memory, and whether it is live data
# C1 = bcb68de (a function keeps its hash), C2 = 6bb4f6d (+ functions share their domain), C3 = 4d0e9b1 (+ field hints, VIEW
# records hashed), C4 = 4aad2dd (+ hints only past eight fields), F = bcd1d0e (+ a thread's constants freed); M = main
source ~/.cargo/env; cd /data
until grep -q "BIG DONE" out/big.out 2>/dev/null; do sleep 2; done
for s in C1 C2 C3 C4; do tar xzf $s.tgz -C src; ( cd src/$s && cargo build --release -q > /data/build-$s.log 2>&1 ) & done; wait
BUILD=C1:LeanRefineProbe,C2:LeanRefineProbe,C3:LeanRefineProbe,C4:LeanRefineProbe python3 build.py 32 > out/build-C.out 2>&1
SIDES=M,C1 python3 ab192.py 3 strict '^LeanRefineProbe$' > out/mem-bisect.out 2>&1
SIDES=C2,C3 python3 ab192.py 3 strict '^LeanRefineProbe$' >> out/mem-bisect.out 2>&1
SIDES=C4,F python3 ab192.py 3 strict '^LeanRefineProbe$' >> out/mem-bisect.out 2>&1
echo "== the allocator giving memory back at once (MIMALLOC_PURGE_DELAY=0)" >> out/mem-bisect.out
MIMALLOC_PURGE_DELAY=0 MIMALLOC_RESET_DELAY=0 OUT=/data/out-purge SIDES=M,F python3 ab192.py 3 strict '^LeanRefineProbe$' >> out/mem-bisect.out 2>&1
echo "== mimalloc's own counts, one run each" >> out/mem-bisect.out
cd /data/flint/lean/formal
for s in M F; do rm -rf /data/md; MIMALLOC_SHOW_STATS=1 /data/ab/$s/fbin/LeanRefineProbe -workers 192 -checkpoint 0 -metadir /data/md -config LeanRefineProbe.cfg LeanRefine.tla > /data/out/mistats-$s.txt 2>&1; done
rm -rf /data/md
echo "MEM DONE $(date -u +%T)" >> /data/out/mem-bisect.out
