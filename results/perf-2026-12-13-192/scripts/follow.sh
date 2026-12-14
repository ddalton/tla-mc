#!/bin/bash
# after the main sequence: more rounds where three could not decide, and one model's memory against the worker count
cd /data
until grep -q "ALL DONE" out/ab.out; do sleep 1; done
python3 ab192.py 10 strict '^(FlintReplicationBounceRaceFixed|FlintTierSession)$' > out/follow.out 2>&1
python3 ab192.py 7 strict '^LeanBarrierLeaseOrphanConverges$' >> out/follow.out 2>&1
echo "== 48 workers" >> out/follow.out
WORKERS=48 python3 ab192.py 1 strict '^LeanRefineProbe$' >> out/follow.out 2>&1
echo "== 96 workers" >> out/follow.out
WORKERS=96 python3 ab192.py 1 strict '^LeanRefineProbe$' >> out/follow.out 2>&1
echo "FOLLOW DONE $(date -u +%T)" >> out/follow.out
