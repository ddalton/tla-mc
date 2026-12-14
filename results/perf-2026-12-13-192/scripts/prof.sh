#!/bin/bash
# after the follow-up rounds: where the two slower-looking models spend their time, A against B
cd /data
until grep -q "FOLLOW DONE" out/follow.out; do sleep 1; done
mkdir -p out/prof
sudo sysctl -q -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0
EV=task-clock,cycles,instructions,cache-misses,cache-references,page-faults,context-switches
one() { # dir module cfg side tag perf-args...
  d=$1; mod=$2; cfg=$3; s=$4; tag=$5; shift 5
  rm -rf /data/md
  ( cd /data/flint/$d && "$@" /data/ab/$s/fbin/$cfg -workers ${W:-192} -checkpoint 0 -metadir /data/md -config $cfg.cfg $mod.tla > /data/out/prof/$tag.out 2>&1 )
  rm -rf /data/md
}
echo "== FlintReplicationBounceRaceFixed against the worker count" > out/prof.out
for w in 24 48 96; do WORKERS=$w python3 ab192.py 5 strict '^FlintReplicationBounceRaceFixed$' 2>&1 | sed "s/^/w$w /" >> out/prof.out; done
for s in A B A B; do
  n=$((n+1))
  one formal FlintReplication FlintReplicationBounceRaceFixed $s frb-stat-$s-$n perf stat -e $EV -o /data/out/prof/frb-stat-$s-$n.txt
done
for s in A B; do
  one formal FlintReplication FlintReplicationBounceRaceFixed $s frb-rec-$s perf record -q -F 2999 -o /data/out/prof/frb-$s.data
  perf report -i /data/out/prof/frb-$s.data --stdio --sort symbol 2>/dev/null | grep -v '^#' | grep -v '^$' | head -70 > /data/out/prof/frb-report-$s.txt
  perf report -i /data/out/prof/frb-$s.data --stdio --sort dso 2>/dev/null | grep -v '^#' | grep -v '^$' | head -8 > /data/out/prof/frb-dso-$s.txt
done
for s in A B; do
  one lean/formal LeanSubtree LeanBarrierLeaseOrphanConverges $s orph-stat-$s perf stat -e $EV -o /data/out/prof/orph-stat-$s.txt
  one lean/formal LeanSubtree LeanBarrierLeaseOrphanConverges $s orph-rec-$s perf record -q -F 199 -o /data/out/prof/orph-$s.data
  perf report -i /data/out/prof/orph-$s.data --stdio --sort symbol 2>/dev/null | grep -v '^#' | grep -v '^$' | head -70 > /data/out/prof/orph-report-$s.txt
  perf report -i /data/out/prof/orph-$s.data --stdio --sort dso 2>/dev/null | grep -v '^#' | grep -v '^$' | head -8 > /data/out/prof/orph-dso-$s.txt
done
rm -f out/prof/*.data
echo "PROF DONE $(date -u +%T)" >> out/prof.out
