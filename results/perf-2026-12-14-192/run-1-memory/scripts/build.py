#!/usr/bin/env python3
"""Both sides' compiled checkers for every model, all at once, each in its own cargo target dir
(one shared target dir builds one crate at a time). Usage: build.py [JOBS_PER_BUILD]"""
import os, re, shutil, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from models import SPECS
AB, F = "/data/ab", "/data/flint"
JOBS = sys.argv[1] if len(sys.argv) > 1 else "8"
def one(a):
    side, (d, mod, cfg, _) = a
    t0 = time.time()
    T = f"/data/src/{side}/target/release/tla-mc"
    gen, tgt, fbin = f"{AB}/{side}/fgen/{cfg}", f"{AB}/{side}/gt/{cfg}", f"{AB}/{side}/fbin"
    os.makedirs(fbin, exist_ok=True); shutil.rmtree(gen, ignore_errors=True)
    p = subprocess.run([T, "-codegen", gen, "-config", f"{cfg}.cfg", f"{mod}.tla"], cwd=f"{F}/{d}", stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if p.returncode != 0 or not os.path.exists(f"{gen}/Cargo.toml"):
        print(f"CODEGEN FAILED {side} {cfg}: {p.stdout.decode(errors='replace')[-300:]}", flush=True); return False
    p = subprocess.run(["cargo", "build", "--release", "-q"], cwd=gen, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                       env=dict(os.environ, CARGO_TARGET_DIR=tgt, CARGO_BUILD_JOBS=JOBS))
    if p.returncode != 0:
        print(f"BUILD FAILED {side} {cfg}: {p.stdout.decode(errors='replace')[-600:]}", flush=True); return False
    name = re.search(r'^name\s*=\s*"(.*)"', open(f"{gen}/Cargo.toml").read(), re.M).group(1)
    shutil.copy(f"{tgt}/release/{name}", f"{fbin}/{cfg}")
    shutil.rmtree(tgt, ignore_errors=True)
    print(f"{time.strftime('%T')} built {side} {cfg} ({name}) {time.time() - t0:.0f}s", flush=True)
    return True
want = [x.split(":") for x in os.environ["BUILD"].split(",")]
todo = [(s, m) for s, cfg in want for m in SPECS if m[2] == cfg]
with ThreadPoolExecutor(len(todo)) as ex:
    res = list(ex.map(one, todo))
print(f"{time.strftime('%T')} build done: {sum(res)} of {len(res)}", flush=True)
