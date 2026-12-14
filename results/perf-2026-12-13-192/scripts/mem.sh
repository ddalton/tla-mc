#!/bin/bash
# after the profiles: the large model stopped after the same level on both sides, for its peak memory
cd /data
until grep -q "PROF DONE" out/prof.out; do sleep 1; done
STOP=30 HARD=240 python3 ab192.py 1 capped > out/mem.out 2>&1
echo "MEM DONE $(date -u +%T)" >> out/mem.out
