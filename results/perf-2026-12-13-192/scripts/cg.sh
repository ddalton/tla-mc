#!/bin/bash
# FlintReplicationBounceRaceFixed at 192 workers: whose calls end in a contended mutex or the kernel, A against B
cd /data/flint/formal
cat > /data/agg2.py <<'PY'
import sys, re, collections
tot = 0; c = collections.Counter(); cur = []
def done():
    global tot
    if not cur: return
    tot += 1
    names = cur
    leaf = names[0]
    kind = "contended mutex" if any("lock_contended" in x or "futex" in x for x in names[:8]) else None
    if kind is None and not ("tla_mc" in leaf or "tlcgen" in leaf or "mi_" in leaf or "memcpy" in leaf or "drop_glue" in leaf or "alloc::" in leaf or "core::" in leaf or "std::" in leaf):
        kind = "kernel/other: " + leaf[:28]
    if kind:
        own = [x for x in names if ("tla_mc" in x or "tlcgen" in x)]
        c[(kind, re.sub(r"::\{closure.*", "::{closure}", own[0])[:64] if own else "?")] += 1
for line in sys.stdin:
    s = line.strip()
    if not s: done(); cur = []; continue
    p = s.split(None, 1)
    if len(p) == 2 and re.fullmatch(r"[0-9a-f]+", p[0]): cur.append(re.sub(r"\+0x[0-9a-f]+.*| \(.*", "", p[1]))
done()
print(f"{tot} samples")
for (k, f), n in c.most_common(14): print(f"  {100*n/tot:5.2f}%  {k:42} under {f}")
PY
for s in A B; do
  rm -rf /data/md
  perf record -q -F 149 --call-graph dwarf,8192 -o /data/out/prof/cg-$s.data /data/ab/$s/fbin/FlintReplicationBounceRaceFixed -workers 192 -checkpoint 0 -metadir /data/md -config FlintReplicationBounceRaceFixed.cfg FlintReplication.tla > /dev/null 2>/data/out/prof/cg-$s.err
  rm -rf /data/md
  echo "== $s" >> /data/out/cg.out
  timeout 150 perf script -i /data/out/prof/cg-$s.data -F ip,sym 2>/dev/null | python3 /data/agg2.py >> /data/out/cg.out 2>&1
done
rm -f /data/out/prof/cg-*.data
echo "CG DONE $(date -u +%T)" >> /data/out/cg.out
