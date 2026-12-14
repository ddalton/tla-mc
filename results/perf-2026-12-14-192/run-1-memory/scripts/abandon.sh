#!/bin/bash
# after the billion-state reruns: free what an exited worker thread left (mimalloc option), main and all fixes
cd /data
until grep -q "BIG2 DONE" out/big2.out 2>/dev/null; do sleep 2; done
echo "page size $(getconf PAGESIZE)" > out/abandon.out
echo "== MIMALLOC_ABANDONED_PAGE_PURGE=1" >> out/abandon.out
MIMALLOC_ABANDONED_PAGE_PURGE=1 OUT=/data/out-abandon SIDES=M,F python3 ab192.py 3 strict '^LeanRefineProbe$' >> out/abandon.out 2>&1
echo "== MIMALLOC_ABANDONED_PAGE_PURGE=1 MIMALLOC_ABANDONED_RECLAIM_ON_FREE=1" >> out/abandon.out
MIMALLOC_ABANDONED_PAGE_PURGE=1 MIMALLOC_ABANDONED_RECLAIM_ON_FREE=1 OUT=/data/out-abandon2 SIDES=M,F python3 ab192.py 3 strict '^LeanRefineProbe$' >> out/abandon.out 2>&1
echo "ABANDON DONE $(date -u +%T)" >> out/abandon.out
