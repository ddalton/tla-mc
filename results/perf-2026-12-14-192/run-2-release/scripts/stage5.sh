#!/bin/bash
# after the last billion-state comparison: FlintExtentsCommit on 0.4.2 (A), main (M) and the four commits (P)
# together, five alternated rounds. P ran it in 1.97 s beside M and in 2.29 s forty minutes later beside A, the
# one model of the 19 that did not repeat, so the three are timed in one session.
cd /data
until grep -q "BIG3 DONE" out/big3.out 2>/dev/null; do sleep 1; done
SIDES=A,M,P OUT=/data/out-fec python3 ab192.py 5 strict '^FlintExtentsCommit$' > out/fec-raw.out 2>&1
python3 summ.py P out-fec/runs.jsonl > out/fec.out 2>&1
python3 - >> out/fec.out <<'PY'
import json
for l in open("/data/out-fec/runs.jsonl"):
    r = json.loads(l); print(f"  {r['side']} round {r['round']}: wall {r['wall']:.2f} rss {r['rss_gb']} kernel {r['sys']} user {r['user']}")
PY
( echo "THP: $(cat /sys/kernel/mm/transparent_hugepage/enabled) defrag: $(cat /sys/kernel/mm/transparent_hugepage/defrag)"; grep -E "AnonHugePages|MemFree|^Cached" /proc/meminfo; uname -r ) >> out/fec.out 2>&1
echo "FEC DONE $(date -u +%T)" >> out/fec.out
