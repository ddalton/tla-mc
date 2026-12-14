#!/usr/bin/env python3
"""A/B of two tla-mc builds' compiled checkers at all the cores of the machine, one run at a time on an
otherwise idle machine, the two sides alternated (A B, B A, A B ...), medians reported as each model finishes.
  ab192.py ROUNDS [KIND=strict|mutation|capped] [regex over cfg names]
env: SIDES=A,B  WORKERS=(all)  OUT=/data/out  STOP=60 (capped: TLAMC_STOP_AFTER_SECS)  HARD=240 (capped: kill)
M = main 90cb4b0 (0.4.3 with #20 and #21), P = 4aad2dd (main and the four perf commits), R = P and the release
of memory between levels (store::release_memory), RX = R with its interval from TLAMC_RELEASE_MS and each call timed.
Each run's lines are timed as they arrive, and the process's peak memory read then, so a capped run says
when it finished each level and what it had used by then."""
import json, math, os, re, shutil, signal, statistics, subprocess, sys, threading, time
from models import SPECS
AB, F = "/data/ab", "/data/flint"
OUT = os.environ.get("OUT", "/data/out")
W = int(os.environ.get("WORKERS") or os.cpu_count())
sides = os.environ.get("SIDES", "A,B").split(",")
rounds = int(sys.argv[1]); kind = sys.argv[2] if len(sys.argv) > 2 else "strict"
filt = re.compile(sys.argv[3]) if len(sys.argv) > 3 else None
STOP, HARD = os.environ.get("STOP", "60"), float(os.environ.get("HARD", "240"))
os.makedirs(f"{OUT}/logs", exist_ok=True)
RES = open(f"{OUT}/runs.jsonl", "a")
FIN = re.compile(r"(\d+) states generated, (\d+) distinct states found\. Depth (\d+)\.(?: Checked in ([\d.]+)s)?")
LVL = re.compile(r"^level (\d+): (\d+) states, wall ([\d.]+) ms, workers busy (\d+)%")

def hwm(pid):
    """the process's peak resident memory so far, GB"""
    try:
        for l in open(f"/proc/{pid}/status"):
            if l.startswith("VmHWM:"): return round(int(l.split()[1]) / 1048576, 2)
    except OSError: pass
    return None

def cpu(pid):
    """the process's user and kernel CPU seconds so far"""
    try:
        f = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
        return round(int(f[11]) / 100, 1), round(int(f[12]) / 100, 1)
    except (OSError, IndexError, ValueError): return None, None

def run(side, d, mod, cfg, k, rnd):
    md = "/data/md"
    shutil.rmtree(md, ignore_errors=True)
    env = dict(os.environ, TLAMC_LEVEL_PROFILE="1")
    env.update(kv.split("=", 1) for kv in os.environ.get(f"ENV_{side}", "").split())   # a side's own settings
    if k == "capped": env["TLAMC_STOP_AFTER_SECS"] = STOP
    cmd = [f"{AB}/{os.environ.get(f'BIN_{side}', side)}/fbin/{cfg}", "-workers", str(W), "-checkpoint", "0", "-metadir", md, "-config", f"{cfg}.cfg", f"{mod}.tla"] + os.environ.get("EXTRA", "").split()
    t0 = time.monotonic()
    p = subprocess.Popen(cmd, cwd=f"{F}/{d}", stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env, start_new_session=True)
    killed = []
    def kill():
        killed.append(1)
        try: os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError: pass
    tm = threading.Timer(HARD if k == "capped" else float(os.environ.get("STRICT_HARD", "1200")), kill); tm.start()
    lines, levels = [], []
    for raw in p.stdout:
        t = time.monotonic() - t0
        s = raw.decode(errors="replace").rstrip("\n"); lines.append(s)
        m = LVL.match(s)
        if m: levels.append((int(m.group(1)), int(m.group(2)), float(m.group(3)) / 1e3, int(m.group(4)), round(t, 3), hwm(p.pid), *cpu(p.pid)))
    _, st, ru = os.wait4(p.pid, 0)
    wall = time.monotonic() - t0
    tm.cancel(); shutil.rmtree(md, ignore_errors=True)
    out = "\n".join(lines)
    open(f"{OUT}/logs/{cfg}-{side}-{rnd}-{int(time.time())}.log", "w").write(out + "\n")
    rc = os.waitstatus_to_exitcode(st)
    f = FIN.search(out)
    lw = sum(l[2] for l in levels)
    rec = dict(cfg=cfg, side=side, kind=k, round=rnd, workers=W, wall=round(wall, 3), rc=rc, killed=bool(killed),
               generated=int(f.group(1)) if f else None, distinct=int(f.group(2)) if f else None, depth=int(f.group(3)) if f else None,
               checked=float(f.group(4)) if f and f.group(4) else None, rss_gb=round(ru.ru_maxrss / 1048576, 2),
               user=round(ru.ru_utime, 1), sys=round(ru.ru_stime, 1),
               busy=round(sum(l[2] * l[3] for l in levels) / lw, 1) if lw else None, levels=levels,
               ok=("No error has been found" in out and rc == 0) if k in ("strict", "big") else ("is violated" in out) if k == "mutation" else (rc == 3 or bool(killed)),
               tail="" if f else out[-300:])
    RES.write(json.dumps(rec) + "\n"); RES.flush()
    return rec

def med(v): return statistics.median(v)
ratios = []
for d, mod, cfg, k in SPECS:
    if k != kind or (filt and not filt.search(cfg)): continue
    R = {s: [] for s in sides}
    for r in range(rounds):
        for s in (sides if r % 2 == 0 else sides[::-1]):
            rec = run(s, d, mod, cfg, k, r)
            if not rec["ok"]: print(f"FAILED {cfg} {s} round {r}: rc {rec['rc']} {rec['tail']}", flush=True)
            R[s].append(rec)
    a, b = sides[0], sides[1]
    if k in ("capped", "big"):
        for r in range(rounds):
            la = {l[0]: l for l in R[a][r]["levels"]}; lb = {l[0]: l for l in R[b][r]["levels"]}
            print(f"{cfg} round {r}: {a} reached level {max(la, default=-1)} (rss {R[a][r]['rss_gb']} GB, wall {R[a][r]['wall']:.0f}s), {b} level {max(lb, default=-1)} (rss {R[b][r]['rss_gb']} GB, wall {R[b][r]['wall']:.0f}s)", flush=True)
            for lv in sorted(set(la) & set(lb)):
                if la[lv][4] >= 1 and (k == "capped" or lv % 2 == 0 or lv == max(la)):
                    print(f"   level {lv:3} {la[lv][1]:>11} states  done at {a} {la[lv][4]:7.1f}s  {b} {lb[lv][4]:7.1f}s  {a}/{b} {la[lv][4] / lb[lv][4]:.2f}x   busy {la[lv][3]}% {lb[lv][3]}%   peak GB {la[lv][5]} {lb[lv][5]}   kernel s {la[lv][7]} {lb[lv][7]}" + ("" if la[lv][1] == lb[lv][1] else f"  ({b}: {lb[lv][1]} states)"), flush=True)
        if k == "capped":
            continue
    okA = [x for x in R[a] if x["ok"]]; okB = [x for x in R[b] if x["ok"]]
    if not okA or not okB: continue
    counts = {(x["generated"], x["distinct"], x["depth"]) for x in okA + okB}
    key = "wall"
    if k == "mutation":   # a run stops at its first violation, wherever its workers were: compare states a second
        ra, rb = med([x["generated"] / x["wall"] for x in okA]), med([x["generated"] / x["wall"] for x in okB])
        print(f"{cfg:36} {a} {med([x['wall'] for x in okA]):7.2f}s {ra / 1e6:6.2f}M gen/s   {b} {med([x['wall'] for x in okB]):7.2f}s {rb / 1e6:6.2f}M gen/s   {a}/{b} {rb / ra:.2f}x (by rate)"
              f"  distinct {sorted(x['distinct'] for x in okA)} {sorted(x['distinct'] for x in okB)}  rss GB {med([x['rss_gb'] for x in okA]):.1f} {med([x['rss_gb'] for x in okB]):.1f}", flush=True)
        continue
    ma, mb = med([x[key] for x in okA]), med([x[key] for x in okB])
    ratios.append(ma / mb)
    print(f"{cfg:36} {a} {ma:7.2f}  {b} {mb:7.2f}  {a}/{b} {ma / mb:.2f}x  distinct {sorted(counts)[0][1]:>10}"
          f"  rss GB {med([x['rss_gb'] for x in okA]):.1f} {med([x['rss_gb'] for x in okB]):.1f}  busy {med([x['busy'] or 0 for x in okA]):.0f}% {med([x['busy'] or 0 for x in okB]):.0f}%"
          + ("" if len(counts) == 1 else f"  COUNTS DIFFER {sorted(counts)}")
          + f"  [{a} {' '.join(f'{x[key]:.2f}' for x in okA)} | {b} {' '.join(f'{x[key]:.2f}' for x in okB)}]", flush=True)
if ratios:
    print(f"geometric mean {sides[0]}/{sides[1]} at {W} workers: {math.exp(sum(map(math.log, ratios)) / len(ratios)):.3f}x over {len(ratios)} models; lowest {min(ratios):.2f}x, highest {max(ratios):.2f}x", flush=True)
