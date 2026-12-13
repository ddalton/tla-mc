#!/usr/bin/env python3
"""A/B of two builds on the Quint examples big enough to time. Usage: ab-quint.py build SIDE.. | run ROUNDS WORKERS interp|compiled SIDE,SIDE"""
import json, os, re, shutil, statistics, subprocess, sys, time, math
S = "/private/tmp/claude-503/s/871720436953/scratchpad"
AB, QX, LIB = f"{S}/ab", f"{S}/qx", f"{S}/qlib"
NAMES = ["classic__distributed__TeachingConcurrency__teaching", "cosmos__ics23__ics23",
         "classic__distributed__TwoLayeredCache__two_layered_cache", "classic__distributed__ewd426__ewd426"]
MOD = {n: m for n, m in json.load(open(f"{QX}/list.json"))}
if sys.argv[1] == "build":
    for side in sys.argv[2:]:
        os.makedirs(f"{AB}/{side}/qbin", exist_ok=True)
        for n in NAMES:
            gen = f"{AB}/{side}/qgen/{n}"
            shutil.rmtree(gen, ignore_errors=True)
            g = subprocess.run([f"{AB}/{side}/tgt/release/tla-mc", "-lib", LIB, "-codegen", gen, "-config", f"{MOD[n]}.cfg", f"{MOD[n]}.tla"], cwd=f"{QX}/{n}", capture_output=True, text=True)
            if g.returncode != 0: print("codegen failed", side, n, g.stderr[-300:]); continue
            b = subprocess.run(["cargo", "build", "--release", "-q"], cwd=gen, capture_output=True, text=True, env={**os.environ, "CARGO_TARGET_DIR": f"{AB}/{side}/gt"})
            if b.returncode != 0: print("build failed", side, n, b.stderr[-600:]); continue
            pkg = re.search(r'name = "([^"]+)"', open(f"{gen}/Cargo.toml").read()).group(1)
            shutil.copy(f"{AB}/{side}/gt/release/{pkg}", f"{AB}/{side}/qbin/{n}")
            print("built", side, n, flush=True)
    sys.exit(0)
rounds, workers, engine, sides = int(sys.argv[2]), [int(w) for w in sys.argv[3].split(",")], sys.argv[4], sys.argv[5].split(",")
RSS = {}
def run(side, n, w):
    md = f"{AB}/md-q{os.getpid()}"
    shutil.rmtree(md, ignore_errors=True)
    exe = f"{AB}/{side}/tgt/release/tla-mc" if engine == "interp" else f"{AB}/{side}/qbin/{n}"
    cmd = ["/usr/bin/time", "-l", "nice", "-n", "15", exe, "-lib", LIB, "-workers", str(w), "-checkpoint", "0", "-metadir", md, "-config", f"{MOD[n]}.cfg", f"{MOD[n]}.tla"]
    t0 = time.monotonic()
    p = subprocess.run(cmd, cwd=f"{QX}/{n}", stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    wall = time.monotonic() - t0
    out = p.stdout.decode(errors="replace")
    shutil.rmtree(md, ignore_errors=True)
    m = re.search(r"(\d+) states generated, (\d+) distinct states found\. Depth (\d+)\.", out)
    if not m or "No error has been found" not in out: return None, wall, out[-300:]
    r = re.search(r"(\d+)\s+maximum resident set size", out)
    RSS.setdefault((side, n, w), []).append(int(r.group(1)) / 1e6 if r else 0)
    return m.groups(), wall, ""
res = {}
for n in NAMES:
    for w in workers:
        t = {s: [] for s in sides}; counts = set()
        for r in range(rounds):
            for s in (sides if r % 2 == 0 else sides[::-1]):
                c, wall, err = run(s, n, w)
                if c is None: print("FAILED", n, s, w, err); continue
                counts.add(c); t[s].append(wall)
        if not all(t[s] for s in sides): continue
        a, b = statistics.median(t[sides[0]]), statistics.median(t[sides[1]])
        res[(n, w)] = a / b
        print(f"{n.split('__')[-1]:20} {engine:8} w{w} {sides[0]} {a:7.2f}  {sides[1]} {b:7.2f}  {a/b:.2f}x  distinct {sorted(counts)[0][1]}"
              f"  rss MB {statistics.median(RSS[(sides[0], n, w)]):.0f} {statistics.median(RSS[(sides[1], n, w)]):.0f}" + ("" if len(counts) == 1 else f"  COUNTS DIFFER {counts}"), flush=True)
for w in workers:
    v = [x for (n, ww), x in res.items() if ww == w]
    if v: print(f"geometric mean {sides[0]}/{sides[1]} {engine} at {w} workers: {math.exp(sum(map(math.log, v))/len(v)):.3f}x over {len(v)} models")
