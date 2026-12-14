#!/bin/bash
cd /data
python3 ab192.py 3 strict   >  out/ab.out 2>&1
python3 ab192.py 3 mutation >> out/ab.out 2>&1
STOP=60 HARD=240 python3 ab192.py 2 capped >> out/ab.out 2>&1
echo "ALL DONE $(date -u +%T)" >> out/ab.out
