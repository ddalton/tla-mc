#!/usr/bin/env python3
"""Every side of a runs.jsonl against one of them. Usage: summ.py REF runs.jsonl [kind]
per model: each side's median wall, the ratio side/REF by median (above 1.00 = REF faster), median peak GB,
median kernel CPU seconds, and the best round of each side"""
import json, math, statistics, sys
ref, path = sys.argv[1], sys.argv[2]; kind = sys.argv[3] if len(sys.argv) > 3 else "strict"
R = {}; order = []; sides = []
for l in open(path):
    r = json.loads(l)
    if r["kind"] != kind or not r["ok"]: continue
    if r["cfg"] not in order: order.append(r["cfg"])
    if r["side"] not in sides: sides.append(r["side"])
    R.setdefault((r["cfg"], r["side"]), []).append(r)
med = statistics.median
others = [s for s in sides if s != ref]
geo = {s: [] for s in others}; geomin = {s: [] for s in others}
print(f"{'model':36} " + " ".join(f"{s:>7}" for s in sides) + "   " + " ".join(f"{s + '/' + ref:>7}" for s in others)
      + "   peak GB " + " ".join(f"{s:>5}" for s in sides) + "   kernel s " + " ".join(f"{s:>6}" for s in sides) + "   best " + " ".join(f"{s:>7}" for s in sides))
for c in order:
    if any((c, s) not in R for s in sides): print(f"{c:36} incomplete"); continue
    w = {s: med([x["wall"] for x in R[(c, s)]]) for s in sides}
    b = {s: min(x["wall"] for x in R[(c, s)]) for s in sides}
    for s in others: geo[s].append(w[s] / w[ref]); geomin[s].append(b[s] / b[ref])
    print(f"{c:36} " + " ".join(f"{w[s]:7.2f}" for s in sides) + "   " + " ".join(f"{w[s] / w[ref]:6.2f}x" for s in others)
          + "           " + " ".join(f"{med([x['rss_gb'] for x in R[(c, s)]]):5.1f}" for s in sides)
          + "            " + " ".join(f"{med([x['sys'] for x in R[(c, s)]]):6.1f}" for s in sides)
          + "        " + " ".join(f"{b[s]:7.2f}" for s in sides))
for s in others:
    if geo[s]:
        g = lambda v: math.exp(sum(map(math.log, v)) / len(v))
        print(f"geometric mean {s}/{ref}: {g(geo[s]):.3f}x by medians (lowest {min(geo[s]):.2f}x, highest {max(geo[s]):.2f}x), {g(geomin[s]):.3f}x by best rounds, over {len(geo[s])} models")
