#!/bin/bash
# after the K runs: main (M) against commits 1-4 + mi_collect (K) on the 19 models that run to the end
source ~/.cargo/env; cd /data
until grep -q "K DONE" out/k.out 2>/dev/null; do sleep 2; done
cp models.py models-two.py; cp models-all.py models.py
BUILD=$(cat build-list.txt) python3 build.py 8 > out/build-19.out 2>&1
SIDES=M,K OUT=/data/out-19 python3 ab192.py 3 strict > out/ab19.out 2>&1
echo "AB19 DONE $(date -u +%T)" >> out/ab19.out
