#!/usr/bin/env python3
"""Compile Quint's README examples to TLA+ (quint compile --target tlaplus), with the main module and the
init/step/invariant its own examples/.scripts/run-example.sh gives each. Usage: quint-compile.py [filter]
Output: $S/qx/<name>/<Module>.tla and compile.log; a line per example."""
import os, re, subprocess, sys
S = "/private/tmp/claude-503/s/871720436953/scratchpad"
EX = f"{S}/quint-src/examples"
QUINT = f"{S}/quint/node_modules/.bin/quint"
OUT = f"{S}/qx"
MAIN = {
    "classic/distributed/ClockSync/clockSync6.qnt": "clock_sync4",
    "classic/distributed/LamportMutex/LamportMutex.qnt": "LamportMutex_3_10",
    "classic/distributed/ReadersWriters/ReadersWriters.qnt": "ReadersWriters_5",
    "classic/distributed/ewd840/ewd840.qnt": "ewd840_3",
    "classic/distributed/TwoPhaseCommit/two_phase_commit.qnt": "two_phase_commit_3",
    "classic/distributed/Paxos/Paxos.qnt": "Paxos_val2_accept3_quorum2",
    "classic/distributed/ConsensusAlgorithm/ConsensusAlg.qnt": "badValues",
    "classic/distributed/ConsensusAlgorithm/KSetAgreementConsensus.qnt": "KSetBadValues",
    "classic/distributed/Bakery/bakery.qnt": "verification",
    "classic/sequential/BinSearch/BinSearch.qnt": "BinSearch10",
    "cosmos/ics20/bank.qnt": "bankTests",
    "cosmos/ics20/denomTrace.qnt": "properChannelsTests",
    "cosmos/ics20/ics20.qnt": "ics20Test",
    "cosmos/ics23/ics23.qnt": "trees",
    "cosmos/lightclient/Lightclient.qnt": "Lightclient_4_3_correct",
    "puzzles/prisoners/prisoners.qnt": "prisoners3",
    "games/secret-santa/secret_santa.qnt": "quint_team_secret_santa",
    "solidity/ERC20/erc20.qnt": "erc20Tests",
    "solidity/SimplePonzi/simplePonzi.qnt": "simplePonziTest",
    "solidity/GradualPonzi/gradualPonzi.qnt": "gradualPonziTest",
    "cosmwasm/zero-to-hero/vote.qnt": "state",
    "spells/BoundedUInt.qnt": "BoundedUInt8Test",
}
# init/step/invariant as its verify arguments name them (the inductive invariants are Apalache's)
ARGS = {
    "classic/distributed/ClockSync/clockSync6.qnt": ["--invariant=skew_inv"],
    "classic/distributed/LamportMutex/LamportMutex.qnt": ["--init=Init", "--step=Next"],
    "classic/distributed/ReadersWriters/ReadersWriters.qnt": ["--init=Init", "--step=Next"],
    "cosmos/lightclient/Lightclient.qnt": ["--init=Init", "--step=Next"],
    "cosmos/tendermint/TendermintModels.qnt": ["--init=n4_f1::Init", "--step=n4_f1::Next", "--invariant=n4_f1::Agreement"],
    "cosmos/ics23/ics23.qnt": ["--init=Init", "--step=Next"],
    "classic/distributed/TeachingConcurrency/teaching.qnt": ["--invariant=correctness"],
    "classic/distributed/TeachingConcurrency/mutex.qnt": ["--invariant=correctness"],
    "classic/distributed/ewd840/ewd840.qnt": ["--invariant=TerminationDetection"],
    "classic/distributed/Bakery/bakery.qnt": ["--invariant=correctness"],
    "language-features/weakFairness.qnt": ["--temporal=notDoneLeadsToDone"],
    "language-features/strongFairness.qnt": ["--temporal=eventuallyHundredDegrees"],
}
files = re.findall(r"^\| \[([^\]]+\.qnt)\]", open(f"{EX}/README.md").read(), re.M)
filt = sys.argv[1] if len(sys.argv) > 1 else ""
ok = 0
for f in files:
    if filt and filt not in f: continue
    name = f[:-4].replace("/", "__")
    d = f"{OUT}/{name}"
    os.makedirs(d, exist_ok=True)
    cmd = [QUINT, "compile", "--target", "tlaplus"] + ([f"--main={MAIN[f]}"] if f in MAIN else []) + ARGS.get(f, []) + [f]
    try:
        p = subprocess.run(cmd, cwd=EX, capture_output=True, text=True, timeout=300)
        out, err, rc = p.stdout, p.stderr, p.returncode
    except subprocess.TimeoutExpired:
        out, err, rc = "", "TIMEOUT", -1
    open(f"{d}/compile.log", "w").write(" ".join(cmd) + "\n" + err)
    m = re.search(r"-+\s*MODULE\s+(\w+)\s*-+", out)
    if rc == 0 and m:
        open(f"{d}/{m.group(1)}.tla", "w").write(out)
        ok += 1
        print(f"ok   {f} -> {m.group(1)}.tla ({len(out)} bytes)", flush=True)
    else:
        print(f"FAIL {f}: {(err.strip().splitlines() or ['no module in the output'])[-1][:120]}", flush=True)
print(f"{ok} compiled")
