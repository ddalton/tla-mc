#!/usr/bin/env python3
"""A/B of two builds on the seven Examples models, runs alternated, medians reported.
Usage: ab.py ROUNDS WORKERS[,WORKERS..] [filter] [compiled|interp] [SIDES=A,B]
Each side is $AB/SIDE: tgt/release/tla-mc (interp) and gt/release/tlcgen-* (compiled)."""
import os, re, statistics, subprocess, sys, shutil, time
S = "/private/tmp/claude-503/s/871720436953/scratchpad"
AB, B = f"{S}/ab", f"{S}/bench"
EX, CM = f"{B}/Examples/specifications", f"{B}/CommunityModules/modules"
SPECS = [("SlushProtocol", "Slush", "SlushSmall", 274678), ("ewd998", "EWD998PCal", "EWD998PCal", 321370),
         ("btree", "MCbtree", "MCbtree", 374727), ("CoffeeCan", "CoffeeCan", "CoffeeCan1000Beans", 501500),
         ("Bakery-Boulangerie", "MCBakery", "MCBakery", 655200), ("lamport_mutex", "MCLamportMutex", "MCLamportMutex", 724274),
         ("transaction_commit", "PaxosCommit", "PaxosCommit", 1321761)]
rounds = int(sys.argv[1]); workers = [int(w) for w in sys.argv[2].split(",")]
filt = sys.argv[3] if len(sys.argv) > 3 else ""
engine = sys.argv[4] if len(sys.argv) > 4 else "compiled"
sides = (sys.argv[5] if len(sys.argv) > 5 else "A,B").split(",")
def exe(side, mod):
    if engine == "interp":
        return f"{AB}/{side}/tgt/release/tla-mc"
    return f"{AB}/{side}/gt/release/tlcgen-{mod.lower()}"
def run(side, d, mod, cfg, w):
    md = f"{AB}/md-{os.getpid()}"
    shutil.rmtree(md, ignore_errors=True)
    cmd = ["/usr/bin/time", "-l", "nice", "-n", "15", exe(side, mod), "-lib", CM, "-workers", str(w), "-checkpoint", "0", "-metadir", md, "-config", f"{cfg}.cfg", f"{mod}.tla"]
    t0 = time.monotonic()
    p = subprocess.run(cmd, cwd=f"{EX}/{d}", stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    wall = time.monotonic() - t0
    out = p.stdout.decode(errors="replace")
    shutil.rmtree(md, ignore_errors=True)
    m = re.search(r"(\d+) states generated, (\d+) distinct states found\. Depth (\d+)\. Checked in ([\d.]+)s", out)
    if not m or p.returncode != 0 or "No error has been found" not in out:
        return None, wall, out[-300:]
    r = re.search(r"(\d+)\s+maximum resident set size", out)
    RSS.setdefault((side, cfg, w), []).append(int(r.group(1)) / 1e6 if r else 0)
    return (int(m.group(1)), int(m.group(2)), int(m.group(3))), wall, ""
allr = {}
RSS = {}
for d, mod, cfg, want in SPECS:
    if filt and filt not in cfg: continue
    for w in workers:
        t = {s: [] for s in sides}; counts = set()
        for r in range(rounds):
            order = sides if r % 2 == 0 else sides[::-1]
            for s in order:
                c, wall, err = run(s, d, mod, cfg, w)
                if c is None: print(f"FAILED {cfg} {s} w{w}: {err}"); continue
                counts.add(c); t[s].append(wall)
        med = {s: statistics.median(t[s]) for s in sides if t[s]}
        ok = len(counts) == 1 and next(iter(counts))[1] == want
        base = med.get(sides[0])
        line = f"{cfg:20} w{w} " + "  ".join(f"{s} {med[s]:7.3f}" for s in med) + "  " + "  ".join(f"{sides[0]}/{s} {base/med[s]:.2f}x" for s in sides[1:] if s in med)
        rss = "  rss MB " + " ".join(f"{s} {statistics.median(RSS.get((s, cfg, w), [0])):.0f}" for s in sides)
        print(line + rss + ("" if ok else f"   COUNTS DIFFER {counts}") + f"   [{' '.join(f'{x:.2f}' for x in t[sides[-1]])}]", flush=True)
        allr[(cfg, w)] = med
import math
for w in workers:
    for s in sides[1:]:
        v = [m[sides[0]] / m[s] for (c, ww), m in allr.items() if ww == w and s in m and sides[0] in m]
        if v: print(f"geometric mean {sides[0]}/{s} at {w} workers: {math.exp(sum(map(math.log, v))/len(v)):.3f}x over {len(v)} models")
