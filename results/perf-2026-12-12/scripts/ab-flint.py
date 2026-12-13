#!/usr/bin/env python3
"""A/B of two builds on a few of flint's slower gate models, compiled, runs alternated. Usage: ab-flint.py ROUNDS WORKERS[,..] [filter]"""
import os, re, statistics, subprocess, sys, shutil, time, math
S = "/private/tmp/claude-503/s/871720436953/scratchpad"
AB, F = f"{S}/ab", f"{S}/flint"
SPECS = [("formal", "FlintTierSession", "FlintTierSession"), ("formal", "FlintReplication", "FlintReplicationBounceRaceFixed"),
         ("lean/formal", "LeanSubtree", "LeanImmutableSyncQueueShippedInvs"), ("lean/formal", "LeanSubtree", "LeanBarrierLeaseSameBytesVerified")]
rounds = int(sys.argv[1]); workers = [int(w) for w in sys.argv[2].split(",")]
filt = sys.argv[3] if len(sys.argv) > 3 else ""
sides = (sys.argv[4] if len(sys.argv) > 4 else "A,B").split(",")
RSS = {}
def run(side, d, mod, cfg, w):
    md = f"{AB}/md-{os.getpid()}"
    shutil.rmtree(md, ignore_errors=True)
    cmd = ["/usr/bin/time", "-l", "nice", "-n", "15", f"{AB}/{side}/fbin/{cfg}", "-workers", str(w), "-checkpoint", "0", "-metadir", md, "-config", f"{cfg}.cfg", f"{mod}.tla"]
    t0 = time.monotonic()
    p = subprocess.run(cmd, cwd=f"{F}/{d}", stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    wall = time.monotonic() - t0
    out = p.stdout.decode(errors="replace")
    shutil.rmtree(md, ignore_errors=True)
    m = re.search(r"(\d+) states generated, (\d+) distinct states found\. Depth (\d+)\.", out)
    if not m or "No error has been found" not in out:
        return None, wall, out[-400:]
    r = re.search(r"(\d+)\s+maximum resident set size", out)
    RSS.setdefault((side, cfg, w), []).append(int(r.group(1)) / 1e6 if r else 0)
    return (int(m.group(1)), int(m.group(2)), int(m.group(3))), wall, ""
res = {}
for d, mod, cfg in SPECS:
    if filt and filt not in cfg: continue
    for w in workers:
        t = {s: [] for s in sides}; counts = set()
        for r in range(rounds):
            for s in (sides if r % 2 == 0 else sides[::-1]):
                c, wall, err = run(s, d, mod, cfg, w)
                if c is None: print(f"FAILED {cfg} {s} w{w}: {err}"); continue
                counts.add(c); t[s].append(wall)
        if not (t[sides[0]] and t[sides[1]]): continue
        a, b = statistics.median(t[sides[0]]), statistics.median(t[sides[1]])
        res[(cfg, w)] = a / b
        print(f"{cfg:36} w{w} {sides[0]} {a:8.2f}  {sides[1]} {b:8.2f}  {sides[0]}/{sides[1]} {a/b:.2f}x  distinct {sorted(counts)[0][1] if counts else '?'}"
              f"  rss MB {statistics.median(RSS[(sides[0], cfg, w)]):.0f} {statistics.median(RSS[(sides[1], cfg, w)]):.0f}"
              + ("" if len(counts) == 1 else f"  COUNTS DIFFER {counts}") + f"  [{' '.join(f'{x:.1f}' for x in t[sides[1]])}]", flush=True)
for w in workers:
    v = [x for (c, ww), x in res.items() if ww == w]
    if v: print(f"geometric mean {sides[0]}/{sides[1]} at {w} workers: {math.exp(sum(map(math.log, v))/len(v)):.3f}x over {len(v)} models")
