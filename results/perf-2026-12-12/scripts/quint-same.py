#!/usr/bin/env python3
"""SIDE's interpreter and closure engine against main's (side A) on every Quint example main finishes or stops on.
Usage: quint-same.py SIDE"""
import json, subprocess, re, shutil, sys
S="/private/tmp/claude-503/s/871720436953/scratchpad"
side=sys.argv[1]
rows=[r for r in json.load(open(f"{S}/qx/classified.json")) if r["kind"]!="timeout"]
def run(binary, name, mod, engine):
    d=f"{S}/qx/{name}"; md=f"{S}/qx-md"
    shutil.rmtree(md,ignore_errors=True)
    try:
        p=subprocess.run([binary,"-engine",engine,"-lib",f"{S}/qlib","-workers","4","-checkpoint","0","-metadir",md,"-config",f"{mod}.cfg",f"{mod}.tla"],cwd=d,capture_output=True,text=True,timeout=120)
        o=p.stdout+p.stderr; rc=p.returncode
    except subprocess.TimeoutExpired:
        o="TIMEOUT"; rc=-1
    shutil.rmtree(md,ignore_errors=True)
    m=re.search(r"(\d+) states generated, (\d+) distinct states found\. Depth (\d+)",o)
    err=[l for l in o.splitlines() if l.startswith("Error") or (l.startswith("tla-mc:") and "loaded in" not in l)]
    # a run that stops on a violation or an error stops where its workers were: only the verdict is compared
    return (rc, (m.groups() if m and rc==0 else None), tuple(e[:100] for e in err[:1]))
same=diff=0
for r in rows:
    for engine in ("interp","closure"):
        a=run(f"{S}/ab/A/tgt/release/tla-mc",r["name"],r["mod"],engine)
        b=run(f"{S}/ab/{side}/tgt/release/tla-mc",r["name"],r["mod"],engine)
        if a==b: same+=1
        else:
            diff+=1; print("DIFFER",engine,r["name"],a,b)
print(f"{same} same, {diff} differ, over {len(rows)} examples x 2 engines")
