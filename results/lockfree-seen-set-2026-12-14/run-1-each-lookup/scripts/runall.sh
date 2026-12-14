#!/bin/bash
cd /data
SIDES=A,L python3 ab192.py 3 strict   >  out/ab.out 2>&1
SIDES=A,L python3 ab192.py 3 mutation >> out/ab.out 2>&1
SIDES=A,L STOP=60 HARD=240 python3 ab192.py 2 capped >> out/ab.out 2>&1
echo "MAIN DONE $(date -u +%T)" >> out/ab.out
SIDES=L,PL python3 ab192.py 3 strict > out/perf-on-top.out 2>&1
echo "TOP DONE $(date -u +%T)" >> out/perf-on-top.out
R='^(FlintReplicationBounceRaceFixed|FlintTierSession|FlintExtentsCommit)$'
echo "== ten rounds: main (A) against the lock-free set (L)" > out/follow.out
SIDES=A,L python3 ab192.py 10 strict "$R" >> out/follow.out 2>&1
echo "== ten rounds: the lock-free set (L) against the perf commits on it (PL)" >> out/follow.out
SIDES=L,PL python3 ab192.py 10 strict "$R" >> out/follow.out 2>&1
echo "== ten rounds: main (A) against the perf commits on the lock-free set (PL)" >> out/follow.out
SIDES=A,PL python3 ab192.py 10 strict "$R" >> out/follow.out 2>&1
sudo dnf -y -q install perf > /dev/null 2>&1
cd /data/flint/formal
for r in 1 2; do for s in A L PL; do rm -rf /data/md
  perf stat -x, -e task-clock,cycles,instructions,context-switches -o /tmp/st.txt /data/ab/$s/fbin/FlintReplicationBounceRaceFixed -workers 192 -checkpoint 0 -metadir /data/md -config FlintReplicationBounceRaceFixed.cfg FlintReplication.tla > /tmp/run.out 2>&1
  echo "$s $(grep -o 'Checked in [0-9.]*s' /tmp/run.out) $(awk -F, '/task-clock/{printf "cpu-s %.1f ", $1/1000} /cycles/{printf "cycles %.0fG ", $1/1e9} /instructions/{printf "instr %.0fG ", $1/1e9} /context-switches/{printf "switches %d", $1}' /tmp/st.txt)"
done; done > /data/out/switches.out 2>&1
rm -rf /data/md
echo "ALL DONE $(date -u +%T)" >> /data/out/follow.out
