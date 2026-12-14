#!/bin/bash
# after the L3 runs: why the perf commits on the lock-free set (PL) double FlintTierSession's CPU time
cd /data
until grep -q "L3 DONE\|L3 BUILD FAILED" out/l3.out 2>/dev/null; do sleep 1; done
mkdir -p out/prof
sudo sysctl -q -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0
echo "== FlintTierSession against the worker count: L, PL" > out/prof2.out
for w in 24 48 96; do WORKERS=$w SIDES=L,PL python3 ab192.py 3 strict '^FlintTierSession$' 2>&1 | grep -v geometric | sed "s/^/w$w /" >> out/prof2.out; done
cd /data/flint/formal
for s in A L PL; do
  rm -rf /data/md
  perf stat -e task-clock,cycles,instructions,cache-misses,context-switches,page-faults -o /data/out/prof/fts-stat-$s.txt /data/ab/$s/fbin/FlintTierSession -workers 192 -checkpoint 0 -metadir /data/md -config FlintTierSession.cfg FlintTierSession.tla > /dev/null 2>&1
  rm -rf /data/md
  perf record -q -F 2999 -o /data/out/prof/fts-$s.data /data/ab/$s/fbin/FlintTierSession -workers 192 -checkpoint 0 -metadir /data/md -config FlintTierSession.cfg FlintTierSession.tla > /dev/null 2>&1
  perf report -i /data/out/prof/fts-$s.data --stdio --sort symbol 2>/dev/null | grep -v '^#' | grep -v '^$' | head -45 > /data/out/prof/fts-report-$s.txt
done
rm -rf /data/md; rm -f /data/out/prof/*.data
echo "PROF2 DONE $(date -u +%T)" >> /data/out/prof2.out
