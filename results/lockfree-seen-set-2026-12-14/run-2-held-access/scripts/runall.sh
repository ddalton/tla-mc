#!/bin/bash
cd /data
SIDES=A,L python3 ab192.py 3 strict   >  out/ab.out 2>&1
echo "A-L DONE $(date -u +%T)" >> out/ab.out
SIDES=L,PL python3 ab192.py 3 strict > out/perf-on-top.out 2>&1
echo "TOP DONE $(date -u +%T)" >> out/perf-on-top.out
R='^(FlintReplicationBounceRaceFixed|FlintTierSession|FlintExtentsCommit)$'
echo "== ten rounds: main (A) against the seen-set branch (L)" > out/follow.out
SIDES=A,L python3 ab192.py 10 strict "$R" >> out/follow.out 2>&1
echo "== ten rounds: the seen-set branch (L) against the perf commits on it (PL)" >> out/follow.out
SIDES=L,PL python3 ab192.py 10 strict "$R" >> out/follow.out 2>&1
echo "== ten rounds: main (A) against the perf commits on the seen-set branch (PL)" >> out/follow.out
SIDES=A,PL python3 ab192.py 10 strict "$R" >> out/follow.out 2>&1
echo "FOLLOW DONE $(date -u +%T)" >> out/follow.out
echo "== the model that stops at its bug" > out/big.out
SIDES=A,L python3 ab192.py 3 mutation >> out/big.out 2>&1
SIDES=A,PL python3 ab192.py 3 mutation >> out/big.out 2>&1
echo "== the model no checker has finished, a minute each" >> out/big.out
SIDES=A,L STOP=60 HARD=240 python3 ab192.py 1 capped >> out/big.out 2>&1
SIDES=A,PL STOP=60 HARD=240 python3 ab192.py 1 capped >> out/big.out 2>&1
echo "BIG DONE $(date -u +%T)" >> out/big.out
mkdir -p out/prof; cd /data/flint/formal
for s in A L PL; do
  rm -rf /data/md
  perf stat -e task-clock,cycles,instructions,cache-misses,context-switches,page-faults -o /data/out/prof/fts-stat-$s.txt /data/ab/$s/fbin/FlintTierSession -workers 192 -checkpoint 0 -metadir /data/md -config FlintTierSession.cfg FlintTierSession.tla > /dev/null 2>&1
  rm -rf /data/md
  perf record -q -F 2999 -o /tmp/fts-$s.data /data/ab/$s/fbin/FlintTierSession -workers 192 -checkpoint 0 -metadir /data/md -config FlintTierSession.cfg FlintTierSession.tla > /dev/null 2>&1
  perf report -i /tmp/fts-$s.data --stdio --sort symbol 2>/dev/null | grep -v '^#' | grep -v '^$' | head -40 > /data/out/prof/fts-report-$s.txt
done
rm -rf /data/md; rm -f /tmp/fts-*.data
echo "ALL DONE $(date -u +%T)" > /data/out/done.out
