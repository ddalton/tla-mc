#!/bin/bash
cd /data
SIDES=M,F python3 ab192.py 5 strict '^LeanRefineProbe$' > out/refine.out 2>&1
echo "REFINE DONE $(date -u +%T)" >> out/refine.out
SIDES=F,A STRICT_HARD=2100 python3 ab192.py 1 big '^LeanP1Size3L3W3$' > out/big.out 2>&1
echo "BIG DONE $(date -u +%T)" >> out/big.out
