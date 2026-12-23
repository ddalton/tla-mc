# tla-mc

[![crates.io](https://img.shields.io/crates/v/tla-mc.svg)](https://crates.io/crates/tla-mc)

**A fast TLA+ model checker, written in Rust.** It reads the same `.tla` and `.cfg`
files as TLC, explores the same state space — down to the same distinct-state
count — and can compile a spec into a native, parallel checker.

- **~6× faster than TLC** on [tlaplus/Examples](https://github.com/tlaplus/Examples)
  models at 8 workers (2.6×–22.8×), ~5× on one worker — [table below](#performance).
- **Scales to 192 cores.** TLC stops getting faster at about 48 workers; tla-mc
  keeps going: ~9× TLC's throughput on a 192-core machine, and a 9.8-billion-state
  model checked in 99 minutes.
- **Exact against TLC.** Same distinct-state counts, same verdicts. With
  `SYMMETRY` + `VIEW`, matching TLC meant matching its internal ordering: exact at
  one worker; with more, which state stands for a symmetric group depends on
  timing, for TLC as well.
- **Safety and liveness**: invariants, action properties `[][A]_v`, `~>`, `<>`,
  `[]<>`, `<>[]`, `IF` over temporal formulas, `WF`/`SF` fairness, `INSTANCE`
  refinement.
- **Beyond memory**: the seen set, the queue and the liveness graph spill to disk;
  long runs checkpoint and resume.
- **Across machines**: `-cluster` spreads one search over several nodes: 4.4×
  on six, and 693 M distinct states in 134 s on 39 ([below](#on-a-cluster));
  safety properties for now.

## Quick start

```sh
cargo install tla-mc   # Rust 1.88+
tla-mc -workers 8 -config MCPaxos.cfg MCPaxos.tla
```

Output follows TLC's: `No error has been found`, `N distinct states found`, a
counterexample trace on a violation. So do the exit codes: 0 when the properties
hold, 12 on a violation, 10 for a false `ASSUME`, 2 for an error.

**For long runs, compile the spec.** `-compile` turns the spec into Rust, builds
it, and runs it with the same arguments:

```sh
tla-mc -compile -workers 8 -config MCPaxos.cfg MCPaxos.tla
```

- **The build is cached** under `~/.cache/tla-mc` (or `TLAMC_CACHE`): the first
  takes ~20 s, later specs ~8 s, a rerun of the same spec none.
- **On many cores, compile.** The interpreter clones shared values as it reads
  them, and at 192 workers it spent most of its time on their reference counts.
  One 17.6 M-state model took 178 s interpreted there, and 5.5 s compiled
  ([#7](https://github.com/ddalton/tla-mc/pull/7)).
- **For runs worth the extra minutes**, `scripts/pgo-build.sh` adds
  profile-guided optimization to a compiled checker: ~8% more.

### Options

| option | |
|---|---|
| `-workers N` | threads (default: all cores) |
| `-compile` | generate, build (cached) and run a native checker; needs `cargo` |
| `-pin`, `-pin=ORDER` | keep each worker on one CPU, one hardware thread per core first (Linux); the orders are below |
| `-lib DIR` | where to find modules not beside the spec (also `TLAMC_LIB`), e.g. the [CommunityModules](https://github.com/tlaplus/CommunityModules) `modules/` directory |
| `-metadir DIR`, `-checkpoint MIN`, `-recover DIR` | where state spills and checkpoints go; resume a stopped run |
| `-fpmem MB`, `-queue-mem MB` | memory for the seen set and the BFS queue before they spill to disk; the defaults are below |
| `-cluster HOST:PORT,...`, `-node K` | one search over several machines, each started with the same list and its own place in it ([below](#on-a-cluster)) |
| `-inbox-mem MB` | on a cluster, memory for the states a node's peers have sent and its workers not yet taken, before they go to a file in the metadir (default 1024 MB) |
| `-ask-mem MB` | on a cluster, memory for the successors a node's workers have asked their owners about and have no answer for, each counted as a decoded state of its level; past it a worker waits for answers (default 1024 MB) |
| `-engine interp\|closure` | the evaluator when not compiled |
| `-codegen DIR` | write the generated checker's crate to `DIR` and stop |
| `-version` | print the version |

- **`-pin=ORDER`**: `compact` (the default) fills one node, then the next;
  `spread` deals workers to the nodes in turn; `llc` to the last-level caches in
  turn.
- **`-fpmem`, `-queue-mem`**: 1024 and 256 MB by default. On Linux, an eighth of
  the memory available each, where that is more.

## Performance

### Against TLC, on tlaplus/Examples

Every model below was checked by both; every distinct-state count matched the
Examples manifest. One run each, wall time in seconds, on an Apple M1 (4
performance + 4 efficiency cores, 8 GB); tla-mc 0.4.3, TLC 1.8.0 on Java 25.

| model | distinct states | TLC, 1 worker | tla-mc compiled, 1 worker | TLC, 8 workers | tla-mc interpreted, 8 | **tla-mc compiled, 8** | vs TLC (8) |
|---|---:|---:|---:|---:|---:|---:|---:|
| SlushSmall | 274,678 | 6.45 | 1.18 | 2.59 | 0.89 | **0.22** | 11.8× |
| EWD998PCal | 321,370 | 29.19 | 6.51 | 7.41 | 7.36 | **1.37** | 5.4× |
| MCbtree | 374,727 | 31.02 | 1.78 | 7.93 | 0.77 | **0.31** | 25.6× |
| CoffeeCan1000Beans | 501,500 | 37.52 | 3.58 | 25.13 | 2.55 | **2.28** | 11.0× |
| MCBakery | 655,200 | 7.36 | 2.33 | 5.62 | 4.76 | **1.48** | 3.8× |
| MCLamportMutex | 724,274 | 11.81 | 3.69 | 4.89 | 2.78 | **0.78** | 6.3× |
| PaxosCommit | 1,321,761 | 134.33 | 19.66 | 27.77 | 9.77 | **4.58** | 6.1× |

- **Geometric mean over TLC: compiled 8.2× at 8 workers, 6.1× at 1; interpreted
  2.9× and 3.2×.**
- **The compile step is not in these times**: 20–23 s per model here, cold. For a
  run TLC finishes in a few seconds, the interpreter is the right tool; for
  anything longer, compile.
- Details, versions and every log:
  [`results/bench-examples-2026-12-14/`](results/bench-examples-2026-12-14/SUMMARY.md).

### At scale

On an AWS c8g.48xlarge (192 Graviton4 cores), on a 756-million-state model
(`LeanP1AllHolds` from [flint](https://github.com/ddalton/flint)):

| | workers | distinct states / s |
|---|---:|---:|
| TLC 1.7.4 | 48 | ~156,000 (93.6 M in its first 600 s) |
| TLC 1.7.4 | 192 | ~150,000 (no faster than 48) |
| **tla-mc compiled** | **192** | **~1,420,000** — the whole model in 531 s |

- **~9× TLC at its best setting.** TLC was not run to completion; its projected
  time was ~84 minutes.
- **A larger model of the same spec**, three syncing writers and **9,821,039,047
  distinct states**, ran to completion in 99 minutes on 192 cores, spilling
  ~790 GB of queue to disk.
- **These runs are from 2026-10-04 to 10-06**, on the code published as 0.1.0.
  They are recorded in flint's `lean/formal/results/2026-10-04-leanp1-gate/`,
  `2026-10-05-ec2/` and `2026-10-06-ec2/`.
- **On 0.4.3, a model of the same spec with 1,417,691,709 distinct states** ran
  to completion in **305 s** on an m8g.48xlarge (192 Graviton4 cores, 742 GB),
  on 2026-12-14: about 4.6 M distinct states a second, its queue kept in memory
  (`-queue-mem 450000`, 414 GB at the peak). 0.4.2 took 407 s on the same machine
  ([`results/perf-2026-12-14-192/`](results/perf-2026-12-14-192/SUMMARY.md)).
- **Neither model of the table has been run again**, so the table understates
  0.4.3: on flint's other lean models at 192 workers, 0.2.0 ran 1.4× faster
  compiled and 0.2.2 another 1.30–1.35×, and 0.4.3 runs 19 of flint's gate
  models 1.17× faster than 0.4.2 ([`CHANGELOG.md`](CHANGELOG.md)).

### On a cluster

`-cluster` runs one search over several machines:

- **Each node keeps the states whose fingerprints it owns**: its part of the seen
  set and of every BFS level, with its own workers, memory and disk.
- **A successor another node owns goes there**: its 8-byte key first, the state
  itself only if the owner says it is new.
- **Node 0 prints the result** and the counterexample, whose states may have been
  found on any node.

Every node needs the same spec, cfg and tla-mc:

```sh
# on each machine, its own place in the list as -node
tla-mc -cluster h0:27470,h1:27470,h2:27470 -node 1 -workers 40 -config MC.cfg MC.tla
# or from a machine that can ssh to them all: builds on the first, copies, starts all
HOSTS="h0 h1 h2" scripts/cluster-run.sh SPECDIR -compile -workers 40 -config MC.cfg MC.tla
```

- **Use a port below 32768.** Above it, Linux gives outgoing connections their
  local ports, and one holding the port makes the listen fail.
- **The list takes names or IP addresses.** Each node looks its peers up once,
  all at once, before it starts waiting for them.
- **Not yet on a cluster**: liveness properties, checkpoints and `-recover`
  (refused).

On nodes of 20 cores each (2× Xeon Silver 4114, 125 GB, 10 GbE), compiled, 40
workers a node, with the same counts on every number of nodes:

| flint model | one node | six nodes | 39 nodes |
|---|---:|---:|---:|
| `LeanP1ReaderScopeHolds` (19.4 M distinct states) | 90.2 s | **20.5 s** (4.4×) | not run |
| `LeanP1AllHolds` (693.2 M distinct, 3.2 G generated, depth 41) | not run | 740 s | **134.3 s** |

- **39 nodes against six.** `LeanP1AllHolds` runs 5.5× faster on 6.5× the nodes:
  5.2 M distinct states/s, each node keeping 17.8 M of them, the widest level
  61 M states and nothing spilled to disk.
- **25 nodes, on 0.4.2.** A flint model of 606 M distinct states (3.1 G
  generated, depth 44) ran in 183 s
  ([#16](https://github.com/ddalton/tla-mc/pull/16)).
- **The largest search finished so far**: 28.0 G distinct states, depth 49, in
  3.1 h on 32 nodes ([#15](https://github.com/ddalton/tla-mc/issues/15)).

**A node that falls behind.** A node takes the states its peers send it only
between blocks of its own work. One that falls behind (a busy machine) would
hold all they send until it ran out of memory, so:

- It holds up to `-inbox-mem` (1024 MB) of them in memory.
- Past that it writes them to a file in its metadir and reads them back in turn.
  It then lags on disk, and the level barrier waits for it.
- A line on stderr says, for each level where that happened, how much went to
  the file.

**A node slow to answer.** A worker keeps each successor it has asked an owner
about, a whole state, until the answer comes. An owner slow to answer (a busy
machine, or a seen set past `-fpmem` that reads disk for its peers' keys) once
left every node holding them by the gigabyte, so:

- A node's workers hold about `-ask-mem` (1024 MB) of them.
- Past that each waits for answers before it expands more, and the cluster
  slows down instead. A worker looks between blocks of up to 256 states, so it
  can go a block past.
- A line on stderr says, for each level where a worker waited, how long.

**The seen set's memory.** Each node says at the start how many fingerprints
its seen set holds in memory, and when it first spills. Node 0's progress line
counts the spills of every node.

How it works: [`docs/DESIGN.md`](docs/DESIGN.md#across-machines--cluster).

### Against other Rust TLA+ model checkers

Same seven models, same machine; 8 workers where the checker is parallel.
Measured 2026-10-07 against tla-mc 0.1.0, whose times are in
[that day's table](results/bench-examples-2026-10-07/SUMMARY.md). The other
checkers have not been run again, so the ratios are that day's.

| checker | models checked correctly (of 7) | where both finished: tla-mc compiled is |
|---|:---:|---|
| **tla-mc** | **7** | — |
| [tlaplusplus](https://github.com/zoratu/tlaplusplus) 1.2.30 | 5 (2 false violations¹) | 3.8×–30× faster (EWD998PCal, MCbtree, CoffeeCan, MCBakery, PaxosCommit) |
| [tla-rs / `tla-checker`](https://github.com/fabracht/tla-rs) 0.23.3 | 1 (single-threaded²) | 92× faster, one thread each (MCLamportMutex: 592 s vs 6.4 s) |
| [tla2](https://github.com/joweeba/tla2) | — | could not be built (a git dependency returns 404) |

1. On SlushSmall and MCLamportMutex tlaplusplus reported an invariant violation
   where the invariant holds: its own evaluation failed (`failed to resolve NoColor`;
   `cannot enumerate Nat`) and was reported as a violation.
2. tla-rs could not parse two of the models, rejected the cfg of three, and was
   killed by the OS on PaxosCommit.

This is one machine and seven models. The logs are in
[`results/bench-examples-2026-10-07/`](results/bench-examples-2026-10-07/), and
its `bench.py` reruns it.

## How it is checked

- **tlaplus/Examples**: tla-mc accepts **128 of the 191** exhaustive-search models
  (Examples `bce9f21`), and **every one it accepts matches TLC's recorded result**
  (verdict and distinct states).
  - It refuses 57 with a message: it never checks less than the cfg asks.
  - It does not finish 6 in 10 minutes. TLC's recorded runtimes for four of them
    are 50 minutes to 7 hours.
  - All 191 were surveyed on 0.2.0
    ([`results/validation-2026-10-30/`](results/validation-2026-10-30/SUMMARY.md)).
    The four accepted since are in the gate, and the 57 refusals were run again
    on 0.4.2
    ([`results/bench-examples-2026-12-12/`](results/bench-examples-2026-12-12/SUMMARY.md)).
- **Against TLC directly**: the 446 entries of
  [flint](https://github.com/ddalton/flint)'s TLA+ gate.
  - **443 decided, all with the gate's expected verdict**, by the interpreter and
    the compiled checker alike. Every planted bug was caught.
  - On the must-hold runs TLC finished, the same distinct-state count: 126 of 128.
    The two others are `SYMMETRY` + `VIEW` worlds, where counts vary with timing
    at several workers, TLC's too.
  - Run on the published 0.1.0 crate, 2026-10-07
    ([`results/validation-2026-10-07/`](results/validation-2026-10-07/SUMMARY.md)),
    and in full again on 0.2.0, on 192 cores
    ([`results/validation-2026-10-30/`](results/validation-2026-10-30/SUMMARY.md)).
- **Its own tests**, several of them checked to fail with the code they guard
  disabled.
- **On every pull request** ([`gate/`](gate/README.md)):
  - the tests;
  - the 117 Examples models it accepts in under 30 s, against their manifests;
  - the 343 fast entries of flint's gate, three of them through `-compile`,
    against the verdicts and exact counts recorded on 0.2.0.

  A change that refuses a model it checked before, or checks one to another
  result, cannot merge.
- **This release, 0.4.3**, passed that gate. The seen set holds what `-fpmem`
  allows and takes no lock; values keep their hashes and share their domains; on
  a cluster a node's workers bound the asks they hold unanswered. On 19 of
  flint's models at 192 workers every count is 0.4.2's and the runs are 1.17×
  faster (geometric mean); a model of 1.42 billion states takes 305 s for 407 s
  at the same peak memory
  ([`results/perf-2026-12-14-192/`](results/perf-2026-12-14-192/SUMMARY.md);
  [#20](https://github.com/ddalton/tla-mc/pull/20),
  [#21](https://github.com/ddalton/tla-mc/pull/21),
  [#22](https://github.com/ddalton/tla-mc/pull/22)).

Earlier releases are in [`CHANGELOG.md`](CHANGELOG.md).

## What it supports

- **Expressions**: sets, functions, records, sequences, `EXCEPT` with `@`,
  `CHOOSE`, `CASE`, lazy `LET`, recursion, `LAMBDA`.
- **Specs and cfgs**: `Init`/`Next` or `SPECIFICATION`, `INVARIANT`, `CONSTRAINT`,
  `CHECK_DEADLOCK`, `SYMMETRY`, `VIEW`, `ASSUME`, `INSTANCE` with `WITH`,
  `EXTENDS`. Theorems and proofs are skipped, as TLC skips them.
- **Modules**: the standard modules; CommunityModules written in TLA+ (through
  `-lib`); Apalache.tla as Quint's TLA+ output uses it (`:=`; `ApaFoldSet`,
  `ApaFoldSeqLeft` and `Repeat` run as loops).
- **Integers** are 64-bit, and an overflow is an error, as TLC's 32-bit one is.
- **Temporal properties** in these shapes: `[][A]_v`, `P ~> Q`, `[](P => <>Q)`, `([]P) => (<>Q)`,
  `<>P`, `[]<>P`, `<>[]P`, `IF c THEN A ELSE B`, conjunctions and `\A` of those,
  with `WF`/`SF` fairness.
- **Not yet**: arbitrary temporal formulas (TLC builds a tableau for any formula),
  `ACTION_CONSTRAINT`, simulation mode, and Java-overridden modules such as
  `Graphs`. A cfg that needs any of these is refused, not partially checked.

## More

- [`docs/DESIGN.md`](docs/DESIGN.md) — how it works and why: the BFS and fingerprints,
  exact `SYMMETRY`/`VIEW`, liveness on disk, the three evaluators, where the time
  went. Written as it was built, inside flint (as `tlc-rs`).
- [`results/`](results/) — the measurements behind every number above.

## License

MIT. `modules/Bags.tla` is the TLA+ standard module, MIT, from
[tlaplus/tlaplus](https://github.com/tlaplus/tlaplus) — see
[`modules/NOTICE.md`](modules/NOTICE.md).
