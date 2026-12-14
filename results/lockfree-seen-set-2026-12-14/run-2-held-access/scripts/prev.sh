#!/bin/bash
# after the queue: the branch before the held access (L3 = dd1557e, an operation for each lookup) against it (L)
source ~/.cargo/env; cd /data
until [ -f out/done.out ]; do sleep 1; done
tar xzf L3.tgz -C src
( cd src/L3 && cargo build --release -q > /data/build-L3.log 2>&1 ) || { echo "L3 BUILD FAILED" > out/prev.out; exit 1; }
python3 - <<'PY' > out/build-L3.out 2>&1
import os, re, shutil, subprocess
from concurrent.futures import ThreadPoolExecutor
from models import SPECS
want = {"FlintExtentsCommit", "FlintTierSession", "FlintReplicationBounceRaceFixed", "ForgeSyncCode", "LeanCoreHoldsSmall"}
def one(m):
    d, mod, cfg, _ = m
    gen, tgt, fbin = f"/data/ab/L3/fgen/{cfg}", f"/data/ab/L3/gt/{cfg}", "/data/ab/L3/fbin"
    os.makedirs(fbin, exist_ok=True)
    subprocess.run(["/data/src/L3/target/release/tla-mc", "-codegen", gen, "-config", f"{cfg}.cfg", f"{mod}.tla"], cwd=f"/data/flint/{d}", stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    p = subprocess.run(["cargo", "build", "--release", "-q"], cwd=gen, env=dict(os.environ, CARGO_TARGET_DIR=tgt))
    name = re.search(r'^name\s*=\s*"(.*)"', open(f"{gen}/Cargo.toml").read(), re.M).group(1)
    shutil.copy(f"{tgt}/release/{name}", f"{fbin}/{cfg}"); print("built", cfg, flush=True)
with ThreadPoolExecutor(8) as ex: list(ex.map(one, [m for m in SPECS if m[2] in want]))
PY
echo "== ten rounds: an operation for each lookup (L3) against the held access (L)" > out/prev.out
SIDES=L3,L python3 ab192.py 10 strict '^(FlintExtentsCommit|FlintTierSession|FlintReplicationBounceRaceFixed)$' >> out/prev.out 2>&1
SIDES=L3,L python3 ab192.py 3 strict '^(ForgeSyncCode|LeanCoreHoldsSmall)$' >> out/prev.out 2>&1
cd /data/flint/formal
for s in L3 L; do
  rm -rf /data/md
  perf stat -e task-clock,cycles,instructions,cache-misses,context-switches,page-faults -o /data/out/prof/fec-stat-$s.txt /data/ab/$s/fbin/FlintExtentsCommit -workers 192 -checkpoint 0 -metadir /data/md -config FlintExtentsCommit.cfg FlintExtents.tla > /dev/null 2>&1
  rm -rf /data/md
  perf record -q -F 2999 -o /tmp/fec-$s.data /data/ab/$s/fbin/FlintExtentsCommit -workers 192 -checkpoint 0 -metadir /data/md -config FlintExtentsCommit.cfg FlintExtents.tla > /dev/null 2>&1
  perf report -i /tmp/fec-$s.data --stdio --sort symbol 2>/dev/null | grep -v '^#' | grep -v '^$' | head -40 > /data/out/prof/fec-report-$s.txt
done
rm -rf /data/md; rm -f /tmp/fec-*.data
echo "PREV DONE $(date -u +%T)" >> /data/out/prev.out
