#!/usr/bin/env python3
"""Inclusive sample counts per function from a macOS `sample` call graph (recursion counted once per stack).
Usage: incl.py FILE.sample [N]"""
import re, sys
t = open(sys.argv[1], errors="replace").read()
tree = t.split("Call graph:")[1].split("Total number in stack")[0].splitlines()
N = int(sys.argv[2]) if len(sys.argv) > 2 else 40
def short(n):
    n = re.sub(r"_R[A-Za-z]*Nt[A-Za-z0-9]*Cs[0-9A-Za-z]+_6tla_mc", "tla_mc:", n)
    n = re.sub(r"Cs[0-9A-Za-z]{10,}_", "", n)
    return n[:95]
rows = []
for l in tree:
    m = re.match(r"^([\s+!:|]*)(\d+)\s+(\S+)", l)
    if m:
        rows.append((len(m.group(1)), int(m.group(2)), m.group(3)))
incl, stack, total = {}, [], 0
for i, (d, n, name) in enumerate(rows):
    while stack and stack[-1][0] >= d:
        stack.pop()
    if "Thread_" in name or name.startswith("Thread"):
        stack = []
    if not any(s[1] == name for s in stack):
        incl[name] = incl.get(name, 0) + n
    stack.append((d, name))
skip = ("start", "thread_start", "_pthread", "semaphore", "std3sys", "__rust", "main", "lang_start", "Thread")
out = [(c, n) for n, c in incl.items() if not any(k in n for k in skip)]
for c, n in sorted(out, reverse=True)[:N]:
    print(f"{c:6} {short(n)}")
