# Four changes to values and the VIEW key, against main (2026-12-12)

Branch `perf-hash-alloc-view`, four commits on main (`bb430ff`, tla-mc 0.4.2):

| commit | what |
|---|---|
| `3d8330d` | a function keeps its hash, in its allocation |
| `43153fb` | a function over a set takes the set's elements as its keys; a record's field names, and a record, tuple or set of constants, come from the constant pool (generated checkers) |
| `babbc9d` | `r.field` looks first where that place in the spec last found it; a VIEW part that is a record is hashed from its fields; with no SYMMETRY the key keeps hashes only |
| `23ca90b` | that hint only for a record of more than eight fields |

Everything here ran on an **Apple M1** (4 performance + 4 efficiency cores, 8 GB),
with another session working on the machine. Runs of main (A) and the branch (G,
`23ca90b`) alternate, three rounds, the median taken; `nice -n 15`; wall time.
Every pair of runs found the same states. **Nothing was run on more than 8
cores**: see "Not measured".

## Checks on `23ca90b` (`checks.txt`)

- `cargo test --release`: 39 passed, none failed.
- The pull-request gate's Examples job: 117 of 117 as the manifests record.
- Quint 0.33.1's README examples, compiled to TLA+ (`quint-examples.txt`): the 40
  of 52 that main finishes or stops on give main's verdict, counts and first error
  on the interpreter and the closure engine (80 runs, none differ).

## Times (`ab.txt`)

tlaplus/Examples, the seven of the README's table:

| model | compiled, 1 worker | compiled, 4 | interpreted, 4 |
|---|---:|---:|---:|
| SlushSmall | 0.97 → 0.93 s (1.04×) | 0.32 → 0.29 s (1.07×) | 1.01× |
| EWD998PCal | 12.06 → 6.39 s (1.89×) | 4.04 → 2.05 s (1.97×) | 1.01× |
| MCbtree | 1.51 → 1.44 s (1.05×) | 0.48 → 0.46 s (1.05×) | 1.00× |
| CoffeeCan1000Beans | 3.10 → 3.06 s (1.01×) | 2.42 → 2.35 s (1.03×) | 1.02× |
| MCBakery | 2.69 → 2.04 s (1.32×) | 2.22 → 1.57 s (1.42×) | 0.98× |
| MCLamportMutex | 3.65 → 3.36 s (1.08×) | 1.17 → 1.07 s (1.09×) | 1.04× |
| PaxosCommit | 27.97 → 19.96 s (1.40×) | 9.30 → 6.34 s (1.47×) | 1.17× |
| geometric mean | 1.23× | 1.27× | 1.03× |

EWD998PCal interpreted at 1 worker: 22.83 → 22.85 s (an earlier single round had
shown 0.94×). MCBakery interpreted at 4 workers, 4.89 → 5.01 s, is the one figure
under 1.00×; its three runs are 4.94–5.04 s.

flint at `cad362d9`, the commit the pull-request gate pins: four of its gate's
slower models, compiled, 4 workers:

| model | distinct | main | branch | |
|---|---:|---:|---:|---:|
| FlintTierSession | 10,698,103 | 11.39 s | 10.06 s | 1.13× |
| FlintReplicationBounceRaceFixed | 7,767,872 | 15.07 s | 13.89 s | 1.08× |
| LeanImmutableSyncQueueShippedInvs | 2,522,269 | 23.50 s | 17.10 s | 1.37× |
| LeanBarrierLeaseSameBytesVerified | 2,400,030 | 21.48 s | 16.99 s | 1.26× |
| geometric mean | | | | 1.21× |

Quint's examples, the four of them large enough to time, 4 workers:

| example | distinct | compiled | interpreted |
|---|---:|---:|---:|
| teaching | 7,216,823 | 7.43 → 5.74 s (1.30×) | 12.39 → 10.71 s (1.16×) |
| ics23 | 1,331,640 | 2.20 → 1.40 s (1.57×) | 2.55 → 1.86 s (1.37×) |
| two_layered_cache | 98,287 | 0.36 → 0.28 s (1.32×) | 0.46 → 0.42 s (1.09×) |
| ewd426 | 117,649 | 0.08 → 0.07 s (1.18×) | 0.15 → 0.14 s (1.09×) |
| geometric mean | | 1.33× | 1.17× |

## Peak memory

Within 10 MB of main on every model under 100 MB and within 5% on every larger
one, but for two that are lower: CoffeeCan1000Beans 269 → 223 MB at 1 worker and
283 → 253 MB at 4, and Quint's ewd426 80 → 63 MB. A function's hash takes its
allocation from 48 bytes to 56, which the allocator rounds to 64 (by itself it took
CoffeeCan to 294 MB); the keys that records and functions now share are what the
two models save. One model's runs differ among themselves by 3–5%
(FlintTierSession, six runs: main 998–1035 MB, the branch 980–1031).

## Where a Lean model's time went, before the third commit

LeanImmutableSyncQueueShippedInvs, compiled, 1 worker, 10 s of samples
(`scripts/incl.py` on `sample`'s output), with the first two commits:

| share of a worker's time | |
|---:|---|
| 24.5% | allocating, freeing and dropping values |
| 18.3% | value operations: `r.field` alone 12.7% |
| 17.9% | the spec's own generated code |
| 12.5% | hashing values |
| 10.4% | encoding states for the queue, decoding them |
| 7.4% | comparing and searching |
| 1.2% | the seen set |

Inclusive: the key under the VIEW 33% (its parts' evaluation 19%, its reset for each
successor 8%), `Next` 63%, invariants 6%. The VIEW (`StrictView`) is 18 variables
and two computed parts, one a record of 38 fields read out of the ghost record.
What the third commit does not touch, and is next for these models: the other
computed part (a function of records with two fields overwritten), the copies an
`EXCEPT` makes, and the queue's encoding.

## Left out

A fifth change, the initial states' checks on every worker, is on the local branch
`perf-init-parallel`, not here. It made MCBakery (all 655,200 of its states
initial) 1.8× faster at 4 workers and Quint's ics23 (1,331,640, all initial) faster
too, but ics23 then peaked at 1154 MB against main's 943: about 200 MB appear while
the workers check and serialize the initial states, and neither keeping the blocks
in the first thread's memory nor returning the workers' buffers to them changed
that. Not understood yet.

## Not measured

- **More than 8 cores.** Each change keeps what it writes in a worker's own memory
  (a function's hash in a value only that worker holds, the field hints and the
  shared keys in its own copy of the constant pool), but that is the design, not a
  measurement. The next step is main against the branch, compiled, at 192 workers
  on a few of flint's larger models.
- Runs longer than a minute, and anything that spills to disk.
- The other Rust checkers, and TLC: its times are in
  [`../bench-examples-2026-12-12/`](../bench-examples-2026-12-12/SUMMARY.md), from
  the same day and machine, on main.

## The files

`ab.txt` and `checks.txt` are the runs' output as printed. `scripts/` has what
produced them: `build-side.sh` and `build-flint.sh` build one side's checkers,
`ab.py`, `ab-flint.py` and `ab-quint.py` run the alternated pairs, `quint-compile.py`
compiles Quint's examples with the arguments its own `run-example.sh` gives each,
`quint-same.py` compares a side with main on them. Their paths are the session's
scratch directory, where the Examples, flint and Quint trees were checked out.
