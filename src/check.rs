//! Breadth-first search over the reachable states, the way TLC does it:
//! only a 64-bit fingerprint of each seen state is kept, parents go to
//! trace logs so a counterexample can be replayed, a level that outgrows
//! its memory budget spills to disk, and each BFS level is expanded by all
//! workers in parallel. See `store`.

use crate::eval::{Bufs, Engine, Expr, PathE, Program};
use crate::liveness::{self, FairInst, Graph, GraphLogs, Inst, Layout};
use crate::store::{self, FpSet, Level, LevelWriter, Meta, Trace, NO_PARENT};
use crate::symkey::{Scratch, SymKey};
use crate::value::{combine, fingerprint, same, var_hash, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub use crate::store::State;

/// States a worker hands to the next level at once: one block, the unit
/// of work (4096 left a spilled level's last blocks to a single worker).
const BATCH: usize = 256;

/// Where a run keeps what does not fit in memory, and when it checkpoints.
pub struct Disk {
    /// created only if needed; the files the run made are removed when it
    /// finishes
    pub metadir: PathBuf,
    /// 0: never
    pub checkpoint_secs: u64,
    /// estimated bytes of one BFS level kept in memory before spilling
    pub queue_mem: u64,
    /// bytes the in-memory fingerprint tables may use before shards
    /// spill to sorted files in the metadir
    pub fp_mem: u64,
    /// resume from the checkpoint in `metadir`
    pub recover: bool,
    /// written into a checkpoint; recovery refuses a mismatch
    pub source_hash: u64,
}

/// The u64s are trace indexes (see `store::Trace`).
pub enum Failure {
    Invariant(String, u64),
    /// a `[][A]_v` property, broken by the step from the state with this
    /// trace index to the given state
    Step(String, u64, State),
    /// a liveness property, with its counterexample already printed
    Liveness(String),
    Deadlock(u64),
    Eval(String, Option<u64>),
    /// a property's initial-state predicate, false in this initial state
    InitProperty(String, u64),
}

pub struct Outcome {
    pub generated: u64,
    pub distinct: usize,
    pub depth: usize,
    pub failure: Option<Failure>,
}

pub struct Checker<'p> {
    /// Diagnostic: stop at the first admitted state whose key is not in
    /// this set (keys of a reference run's states).
    pub reference: Option<std::collections::HashSet<u64>>,
    pub p: &'p Program,
    pub e: &'p dyn Engine,
    /// the key under SYMMETRY/VIEW; None for the plain fingerprint
    pub sk: Option<SymKey<'p>>,
    /// scratch buffers for evaluating VIEW beside an action in progress
    pub vbufs: Mutex<Vec<Scratch>>,
    pub workers: usize,
    /// `-pin`: worker w runs on CPU `pin[w % len]` (see `topo`)
    pub pin: Option<Vec<usize>>,
    pub progress: bool,
    /// property leaves, instantiated; fairness instances
    pub props: Vec<Inst<'p>>,
    /// the indices in `props` of the step properties `[][A]_v`
    pub steps: Vec<usize>,
    pub fair: Vec<FairInst<'p>>,
    /// per invariant (constraint) part: the variables it reads, None when
    /// that is not known (see `reads`)
    inv_reads: Vec<Option<Box<[u32]>>>,
    con_reads: Vec<Option<Box<[u32]>>>,
    /// where each liveness instance's predicate bits sit in a graph node
    pub lay: Layout,
    pub disk: Disk,
    /// `-cluster`: this node's part in a search over several machines
    pub net: Option<std::sync::Arc<crate::cluster::Net>>,
}

/// Mark the state variables `e` reads, through operator bodies and LET
/// definitions. False if it reads the next state or asks ENABLED, whose
/// value depends on more than the variables named.
fn reads(p: &Program, e: &Expr, out: &mut [bool], ops: &mut [bool], lets: &mut [bool]) -> bool {
    let mut r = |x: &Expr| reads(p, x, out, ops, lets);
    match e {
        Expr::Var(i) => {
            out[*i as usize] = true;
            true
        }
        Expr::Primed(_) | Expr::Enabled(_) => false,
        Expr::Const(_) | Expr::Local(_) => true,
        Expr::Call(op, args) => {
            if !args.iter().all(&mut r) {
                return false;
            }
            if std::mem::replace(&mut ops[*op as usize], true) {
                return true;
            }
            reads(p, &p.ops[*op as usize].body, out, ops, lets)
        }
        Expr::LetRef(_, id) => {
            if std::mem::replace(&mut lets[*id as usize], true) {
                return true;
            }
            reads(p, &p.lets[*id as usize], out, ops, lets)
        }
        Expr::Lazy(defs, body) => {
            for &(_, id) in defs.iter() {
                if !std::mem::replace(&mut lets[id as usize], true) && !reads(p, &p.lets[id as usize], out, ops, lets) {
                    return false;
                }
            }
            reads(p, body, out, ops, lets)
        }
        Expr::Memo(_, primed, x) => !primed && r(x),
        Expr::And(v) | Expr::Or(v) | Expr::SetEnum(v) | Expr::Product(v) | Expr::Tuple(v) | Expr::Builtin(_, v) => v.iter().all(r),
        Expr::Not(a) | Expr::Un(_, a) | Expr::Field(a, _) => r(a),
        Expr::Implies(a, b) | Expr::FuncSet(a, b) | Expr::App(a, b) | Expr::Bin(_, a, b) | Expr::SelectSeq(a, _, b) => r(a) && r(b),
        Expr::If(a, b, c) => r(a) && r(b) && r(c),
        Expr::Case(arms, o) => arms.iter().all(|(a, b)| r(a) && r(b)) && o.as_deref().is_none_or(&mut r),
        Expr::Let(defs, body) => defs.iter().all(|(_, d)| r(d)) && r(body),
        Expr::Quant(_, bs, body) | Expr::SetMap(bs, body) | Expr::FuncCons(bs, body) => bs.iter().all(|b| r(&b.set)) && r(body),
        Expr::Choose(b, body) | Expr::SetFilter(b, body) => r(&b.set) && r(body),
        Expr::Fold(f) => r(&f.init) && r(&f.over) && r(&f.body),
        Expr::Record(fs) | Expr::RecSet(fs) => fs.iter().all(|(_, x)| r(x)),
        Expr::Except(base, ups) => {
            r(base)
                && ups.iter().all(|u| u.path.iter().all(|q| if let PathE::Idx(x) = q { r(x) } else { true }) && r(&u.val))
        }
    }
}

/// Per predicate: the variables it reads, or None (see `reads`).
fn read_sets(p: &Program, list: &[crate::eval::Rooted<Expr>]) -> Vec<Option<Box<[u32]>>> {
    list.iter()
        .map(|r| {
            let mut out = vec![false; p.vars.len()];
            let ok = reads(p, &r.body, &mut out, &mut vec![false; p.ops.len()], &mut vec![false; p.lets.len()]);
            ok.then(|| (0..out.len() as u32).filter(|&i| out[i as usize]).collect())
        })
        .collect()
}

impl<'p> Checker<'p> {
    pub fn new(p: &'p Program, e: &'p dyn Engine, workers: usize) -> Result<Checker<'p>, String> {
        let (props, fair) = liveness::instances(p)?;
        let disk = Disk {
            metadir: std::env::temp_dir().join(format!("tla-mc-{}", std::process::id())),
            checkpoint_secs: 0,
            queue_mem: 1 << 30,
            fp_mem: u64::MAX,
            recover: false,
            source_hash: 0,
        };
        let lay = liveness::layout(&props);
        let steps = props.iter().enumerate().filter(|(_, i)| matches!(i.leaf, crate::eval::TProp::ActionBox(..))).map(|(k, _)| k).collect();
        let (inv_reads, con_reads) = (read_sets(p, &p.invariants), read_sets(p, &p.constraints));
        Ok(Checker { reference: None, p, e, sk: SymKey::new(p, e), vbufs: Default::default(), workers, pin: None, progress: true, props, steps, fair, inv_reads, con_reads, lay, disk, net: None })
    }

    pub fn needs_graph(&self) -> bool {
        self.props.iter().any(|i| liveness::is_graph_leaf(i.leaf))
    }

    /// Every transition must be seen, not only those into new states.
    fn keep_all(&self) -> bool {
        self.needs_graph() || self.props.iter().any(|i| matches!(i.leaf, crate::eval::TProp::ActionBox(..)))
    }

    /// A property's state-predicate leaves (`Init` of `Init /\ [][Next]_v`)
    /// hold in each initial state.
    fn init_ok(&self, st: &[Value], bufs: &mut Bufs) -> Result<Option<String>, String> {
        for i in &self.props {
            if let crate::eval::TProp::Init(e) = i.leaf {
                if i.guard_holds(self.p, st, bufs)? && !liveness::eval_env(self.p, e, i.frame, &i.env, st, None, bufs)?.as_bool()? {
                    return Ok(Some(i.name.clone()));
                }
            }
        }
        Ok(None)
    }

    /// `[]P` properties are invariants.
    fn always_ok(&self, st: &[Value], bufs: &mut Bufs) -> Result<Option<String>, String> {
        for i in &self.props {
            if let crate::eval::TProp::Always(e) = i.leaf {
                if !liveness::eval_env(self.p, e, i.frame, &i.env, st, None, bufs)?.as_bool()? {
                    return Ok(Some(i.name.clone()));
                }
            }
        }
        Ok(None)
    }

    fn successors(&self, st: &[Value], bufs: &mut Bufs, out: &mut Vec<State>) -> Result<(), String> {
        let p = self.p;
        let nvars = p.vars.len();
        let mut cx = bufs.cx(st, nvars, p.next.frame);
        self.e.next(&mut cx, &mut |cx| {
            let mut s = Vec::with_capacity(nvars);
            for (i, v) in cx.next.iter().enumerate() {
                match v {
                    Some(v) => s.push(v.clone()),
                    None => return Err(format!("a step of Next leaves {}' unassigned", p.vars[i])),
                }
            }
            out.push(s.into_boxed_slice());
            Ok(())
        })
    }

    /// Expand one state for the BFS. Successors already seen are dropped
    /// before they are ever allocated; the rest come back with their
    /// fingerprints. Returns (parent fingerprint, successors generated).
    fn expand(
        &self,
        st: &[Value],
        seen: &mut store::Access<'_>,
        bufs: &mut Bufs,
        hv: &mut Vec<u64>,
        hs: &mut Vec<u64>,
        sc: &mut Scratch,
        out: &mut Vec<(u64, State, u8)>,
    ) -> Result<(u64, u64), String> {
        let p = self.p;
        let nvars = p.vars.len();
        let keep_all = self.keep_all();
        if let Some(sk) = &self.sk {
            let Scratch { parent, succ, changed, bufs: vbufs } = sc;
            sk.reset(parent);
            changed.clear();
            changed.resize(nvars, false);
            let r = (|| {
                let pfp = sk.key(st, changed, parent, succ, vbufs)?;
                let mut n = 0u64;
                let mut cx = bufs.cx(st, nvars, p.next.frame);
                self.e.next(&mut cx, &mut |cx| {
                    n += 1;
                    let mut s = Vec::with_capacity(nvars);
                    for (i, v) in cx.next.iter().enumerate() {
                        match v {
                            Some(v) => {
                                changed[i] = !same(v, &st[i]);
                                s.push(v.clone());
                            }
                            None => return Err(format!("a step of Next leaves {}' unassigned", p.vars[i])),
                        }
                    }
                    sk.reset(succ);
                    let fp = sk.key(&s, changed, parent, succ, vbufs)?;
                    if keep_all || !(self.mine(fp) && seen.contains(fp)?) {
                        out.push((fp, s.into_boxed_slice(), 0));
                    }
                    Ok(())
                })?;
                Ok((pfp, n))
            })();
            return r;
        }
        // every transition must meet the step properties, but with no
        // liveness graph a transition into a state already seen needs
        // nothing else (L4W3, 2026-10-06: building, then dropping, the
        // ~3 in 4 successors already seen was a quarter of the run)
        let early = keep_all && !self.steps.is_empty() && !self.needs_graph();
        let no_constraints = self.p.constraints.is_empty();
        // hv[i]: the hash of variable i (with no SYMMETRY or VIEW, `sk` is
        // None). A successor starts from the parent's hashes and rehashes
        // only the variables it changed.
        hv.clear();
        hv.extend(st.iter().map(store::hash_shared));
        let pfp = combine(hv);
        let mut n = 0u64;
        let mut cx = bufs.cx(st, nvars, p.next.frame);
        self.e.next(&mut cx, &mut |cx| {
            n += 1;
            if let Some(i) = cx.next.iter().position(|v| v.is_none()) {
                return Err(format!("a step of Next leaves {}' unassigned", p.vars[i]));
            }
            // only an assigned variable can differ from the parent's (see
            // `Cx::assigned`)
            hs.clear();
            hs.extend_from_slice(hv);
            for &i in cx.assigned.iter() {
                let v = cx.next[i as usize].as_ref().unwrap();
                if !same(v, &st[i as usize]) {
                    hs[i as usize] = var_hash(v);
                }
            }
            let fp = combine(hs);
            if early {
                // the step properties on the successor as the action left
                // it: one into a state already seen needs nothing more and
                // is never built. One that fails, or that this engine cannot
                // check here, goes to `search` unmarked, which checks it
                // again and reports it in its place.
                let ok = self.steps.iter().all(|&pi| matches!(self.e.step_prop_nx(pi, st, &cx.next[..]), Some(Ok(true))));
                if !ok {
                    out.push((fp, cx.next.iter().map(|v| v.clone().unwrap()).collect(), 0));
                } else if no_constraints && self.mine(fp) {
                    // no constraint can turn it away: claim it now, one
                    // shard lock as `search` would take (a `contains` here
                    // as well cost more than the allocations it saved at
                    // 192 workers, 2026-10-07)
                    if seen.insert(fp)? {
                        out.push((fp, cx.next.iter().map(|v| v.clone().unwrap()).collect(), 2));
                    }
                } else if !(self.mine(fp) && seen.contains(fp)?) {
                    out.push((fp, cx.next.iter().map(|v| v.clone().unwrap()).collect(), 1));
                }
                return Ok(());
            }
            if keep_all || !(self.mine(fp) && seen.contains(fp)?) {
                out.push((fp, cx.next.iter().map(|v| v.clone().unwrap()).collect(), 0));
            }
            Ok(())
        })?;
        Ok((pfp, n))
    }

    /// A cluster node's failure before its first level, reported at the
    /// first barrier as any other node's would be at the end of a level.
    fn bail_cluster(&self, net: &crate::cluster::Net, seen: &FpSet, generated: u64, depth: usize, failure: Option<Failure>) -> (Outcome, Option<Failure>) {
        let s = crate::cluster::Summary { queued: 0, on_disk: 0, generated, distinct: seen.len() as u64, spills: seen.spills.load(Ordering::Relaxed) };
        match net.barrier(&s, failure) {
            Ok(d) => (Outcome { generated: d.totals.generated, distinct: d.totals.distinct as usize, depth, failure: None }, d.failure),
            Err(e) => (Outcome { generated, distinct: seen.len(), depth, failure: None }, Some(Failure::Eval(e, None))),
        }
    }

    /// Does this node own key `fp` (always, on one machine)? Only the
    /// owner's part of the seen set can say whether it is new.
    #[inline]
    fn mine(&self, fp: u64) -> bool {
        self.net.as_ref().is_none_or(|n| n.owner(fp) == n.me)
    }

    /// A state's fingerprint: under SYMMETRY, the least fingerprint of its
    /// images under the permutations, so every state in an orbit gets one
    /// (TLC's rule). The queue keeps the actual state.
    pub fn fp(&self, st: &[Value]) -> u64 {
        self.key_of(st).unwrap_or(0)
    }

    /// A state's seen-set key, computed without a parent to reuse.
    pub fn key_of(&self, st: &[Value]) -> Result<u64, String> {
        match &self.sk {
            None => Ok(fingerprint(st)),
            Some(sk) => sk.key_alone(st, &mut Scratch::default()),
        }
    }

    /// The first of the invariants (or, with `constraints`, the state
    /// constraints) that `st` violates. `changed`: which variables differ
    /// from the parent's, which satisfied every part; a part that reads
    /// none of them holds again.
    fn holds(&self, constraints: bool, st: &[Value], changed: Option<&[bool]>, bufs: &mut Bufs) -> Result<Option<String>, String> {
        let (list, reads) = if constraints { (&self.p.constraints, &self.con_reads) } else { (&self.p.invariants, &self.inv_reads) };
        let needed = |i: usize| match (changed, &reads[i]) {
            (Some(chg), Some(vars)) => vars.iter().any(|&v| chg[v as usize]),
            _ => true,
        };
        if !(0..list.len()).any(needed) {
            return Ok(None);
        }
        // one context for every part: they read the same state, and none
        // writes the next state
        let frame = list.iter().map(|r| r.frame).max().unwrap_or(0);
        let mut cx = bufs.cx(st, self.p.vars.len(), frame);
        for (i, r) in list.iter().enumerate() {
            if !needed(i) {
                continue;
            }
            cx.base = 0;
            cx.frame = r.frame as usize;
            let ok = if constraints { self.e.constraint(i, &mut cx) } else { self.e.invariant(i, &mut cx) };
            if !ok.map_err(|e| format!("evaluating {}: {e}", r.name))? {
                return Ok(Some(r.name.clone()));
            }
        }
        Ok(None)
    }

    pub fn init_states(&self, bufs: &mut Bufs) -> Result<Vec<State>, String> {
        let p = self.p;
        let nvars = p.vars.len();
        let empty: Vec<Value> = vec![];
        let mut out = Vec::new();
        let mut cx = bufs.cx(&empty, nvars, p.init.frame);
        self.e.init(&mut cx, &mut |cx| {
            let mut s = Vec::with_capacity(nvars);
            for (i, v) in cx.next.iter().enumerate() {
                match v {
                    Some(v) => s.push(v.clone()),
                    None => return Err(format!("Init leaves {} unassigned", p.vars[i])),
                }
            }
            out.push(s.into_boxed_slice());
            Ok(())
        })?;
        Ok(out)
    }

    pub fn run(&self) -> Outcome {
        let t0 = Instant::now();
        let meta = Meta::new(self.disk.metadir.clone());
        store::raise_fd_limit();
        let seen = std::sync::Arc::new(FpSet::new(self.disk.fp_mem, meta.dir.clone()));
        if let Some(net) = &self.net {
            // peers' keys are claimed in it as they ask
            net.set_seen(seen.clone());
        }
        let mut trace = Trace::new(self.workers);
        if let Some(net) = &self.net {
            trace.set_node(net.me);
        }
        let mut glogs = GraphLogs::new(self.workers);
        let (mut out, failure) = self.search(&meta, &seen, &mut trace, &mut glogs, t0);
        // on a cluster node 0 reports; the others keep their trace records
        // for it until it is done
        if let Some(net) = self.net.as_ref().filter(|n| n.me != 0) {
            if let Err(e) = net.serve(&trace) {
                eprintln!("tla-mc: node {}: {e}", net.me);
            }
            drop(trace);
            self.clean(&meta);
            out.failure = failure;
            return out;
        }
        if let Some(f) = &failure {
            let idx = match f {
                Failure::Invariant(_, i) | Failure::Deadlock(i) | Failure::Step(_, i, _) | Failure::InitProperty(_, i) => Some(*i),
                Failure::Eval(_, i) => *i,
                Failure::Liveness(_) => None,
            };
            if let Some(idx) = idx {
                let n = self.print_trace(&trace, idx);
                if let Failure::Step(_, _, s) = f {
                    self.show(n, s);
                }
            }
        }
        if let Some(net) = &self.net {
            net.finish();
        }
        drop(trace);
        self.clean(&meta);
        out.failure = failure;
        out
    }

    /// Remove what the run wrote (never anything else in the directory).
    fn clean(&self, meta: &Meta) {
        if !meta.dir.is_dir() {
            return;
        }
        if let Ok(rd) = std::fs::read_dir(&meta.dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("ckpt") {
                    let _ = std::fs::remove_dir_all(e.path());
                } else if n.starts_with("inbox-node") {
                    // a cluster node's inbox file: its shutdown removes it, but
                    // a node that lost a peer never gets there
                    let _ = std::fs::remove_file(e.path());
                } else if (n.starts_with("trace-") || n.starts_with("queue-") || n.starts_with("fpset-") || n.starts_with("graph-"))
                    && (n.ends_with(".bin") || n.ends_with(".tmp"))
                {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let _ = std::fs::remove_dir(&meta.dir);
    }

    fn search(&self, meta: &Meta, seen: &FpSet, trace: &mut Trace, glogs: &mut GraphLogs, t0: Instant) -> (Outcome, Option<Failure>) {
        let mut bufs = Bufs::default();
        let graph = self.needs_graph();
        let keep_all = self.keep_all();
        let nvars = self.p.vars.len();
        let sv = liveness::sub_vars(self.p, &self.fair);
        let mut init_keys: Vec<u64> = Vec::new();
        let done = |generated, depth, failure| (Outcome { generated, distinct: seen.len(), depth, failure: None }, failure);
        // before the first level: a cluster node that fails here still
        // reports, or every other node would wait for it at the first barrier
        let bail = |generated, depth, failure| match &self.net {
            None => done(generated, depth, failure),
            Some(net) => self.bail_cluster(net, seen, generated, depth, failure),
        };

        let mut frontier = Level::default();
        let mut depth = 1;
        let mut generated = 0u64;
        if self.disk.recover {
            match store::recover(meta, self.disk.source_hash, nvars, seen, trace) {
                Ok(s) => {
                    eprintln!(
                        "recovered from {}: depth {}, {} generated, {} distinct, {} on queue",
                        meta.dir.join("ckpt").display(),
                        s.depth,
                        s.generated,
                        seen.len(),
                        s.level.len()
                    );
                    if graph {
                        if let Err(e) = glogs.truncate(meta, &s.graph_logs) {
                            return done(0, 0, Some(Failure::Eval(format!("-recover: {e}"), None)));
                        }
                        init_keys = s.graph_inits.clone();
                    }
                    (depth, generated, frontier) = (s.depth, s.generated, s.level);
                }
                Err(e) => return done(0, 0, Some(Failure::Eval(format!("-recover: {e}"), None))),
            }
        } else {
            let inits = match self.init_states(&mut bufs) {
                Ok(v) => v,
                Err(e) => return bail(generated, 0, Some(Failure::Eval(e, None))),
            };
            let mut log = trace.logs[0].lock().unwrap();
            let mut init_level: Vec<(u64, State)> = Vec::new();
            for s in inits {
                generated += 1;
                let fp = match self.key_of(&s) {
                    Ok(fp) => fp,
                    Err(e) => return bail(generated, 0, Some(Failure::Eval(e, None))),
                };
                if !self.mine(fp) {
                    // another node's: it counts it
                    generated -= 1;
                    continue;
                }
                match self.holds(true, &s, None, &mut bufs) {
                    Ok(None) => {}
                    Ok(Some(_)) => continue,
                    Err(e) => return bail(generated, 0, Some(Failure::Eval(e, None))),
                }
                let new = match seen.insert(fp) {
                    Ok(b) => b,
                    Err(e) => return bail(generated, 0, Some(Failure::Eval(e, None))),
                };
                if new {
                    let idx = match log.append(meta, fp, NO_PARENT) {
                        Ok(i) => i,
                        Err(e) => return bail(generated, 1, Some(Failure::Eval(e, None))),
                    };
                    match self.init_ok(&s, &mut bufs) {
                        Ok(None) => {}
                        Ok(Some(name)) => return bail(generated, 1, Some(Failure::InitProperty(name, idx))),
                        Err(e) => return bail(generated, 1, Some(Failure::Eval(e, Some(idx)))),
                    }
                    let held = self.holds(false, &s, None, &mut bufs).and_then(|r| match r {
                        None => self.always_ok(&s, &mut bufs),
                        some => Ok(some),
                    });
                    match held {
                        Ok(None) => {
                            if graph {
                                init_keys.push(fp);
                            }
                            init_level.push((idx, s))
                        }
                        Ok(Some(inv)) => return bail(generated, 1, Some(Failure::Invariant(inv, idx))),
                        Err(e) => return bail(generated, 1, Some(Failure::Eval(e, Some(idx)))),
                    }
                }
            }
            for part in init_level.chunks(BATCH) {
                frontier.push_mem(part);
            }
        }
        let trace = &*trace;
        let glogs = &*glogs;

        // a cluster's totals, as node 0 last summed them; whether any node
        // has states to expand
        let mut totals: Option<crate::cluster::Summary> = None;
        if let Some(net) = &self.net {
            let s = crate::cluster::Summary { queued: frontier.len(), on_disk: 0, generated, distinct: seen.len() as u64, spills: seen.spills.load(Ordering::Relaxed) };
            match net.barrier(&s, None) {
                Ok(d) if d.go => totals = Some(d.totals),
                Ok(d) => return (Outcome { generated: d.totals.generated, distinct: d.totals.distinct as usize, depth, failure: None }, d.failure),
                Err(e) => return done(generated, depth, Some(Failure::Eval(e, None))),
            }
        }
        let failure: Mutex<Option<Failure>> = Mutex::new(None);
        // on a cluster, every node's workers stop when any node fails
        let own_stop = AtomicBool::new(false);
        let stop: &AtomicBool = self.net.as_ref().map_or(&own_stop, |n| &n.abort);
        let gen_total = AtomicU64::new(generated);
        let mut last_report = Instant::now();
        let ckpt_every = Duration::from_secs(self.disk.checkpoint_secs);
        let mut last_ckpt = Instant::now();
        let mut next_live_check = 1000usize;
        let mut spilled = false;
        // a cluster node goes on while any node has states left: node 0
        // says when the search is over
        while self.net.is_some() || !frontier.is_empty() {
            if self.disk.checkpoint_secs > 0 && last_ckpt.elapsed() >= ckpt_every {
                let t = Instant::now();
                let g = gen_total.load(Ordering::Relaxed);
                let gl = if graph {
                    if let Err(e) = glogs.flush_all(meta) {
                        return done(g, depth, Some(Failure::Eval(format!("checkpoint: {e}"), None)));
                    }
                    Some((glogs.lengths(), init_keys.as_slice()))
                } else {
                    None
                };
                if let Err(e) = store::checkpoint(meta, self.disk.source_hash, seen, trace, depth, g, &frontier, gl) {
                    return done(g, depth, Some(Failure::Eval(format!("checkpoint: {e}"), None)));
                }
                if self.progress {
                    eprintln!(
                        "checkpoint: {} (depth {depth}, {} distinct, {} on queue) in {:.1}s",
                        meta.dir.join("ckpt").display(),
                        seen.len(),
                        frontier.len(),
                        t.elapsed().as_secs_f64()
                    );
                }
                last_ckpt = Instant::now();
            }
            let writer = LevelWriter::new(meta, depth + 1, self.disk.queue_mem);
            let mem_cursor = AtomicUsize::new(0);
            // blocks sized so the next level (about this one's size) has
            // ~16 per worker
            let batch = (frontier.len() as usize / (self.workers * 16)).clamp(1, BATCH);
            let blk_cursor = AtomicUsize::new(0);
            let frontier_ref = &frontier;
            let lvl_t0 = Instant::now();
            let busy_ns = AtomicU64::new(0);
            let busy = &busy_ns;
            if let Some(net) = &self.net {
                // the successors a worker may hold unanswered: its share of
                // -ask-mem, by what a state of this level takes decoded (a
                // successor is one, held with its key, parent and changes),
                // and never under a few batches
                let state = frontier.state_mem(nvars).ok().flatten().unwrap_or(0);
                let per = state + std::mem::size_of::<crate::cluster::Pending>() as u64;
                net.begin_level(((net.ask_mem() as u64 / self.workers as u64 / per) as usize).max(4 * BATCH));
            }
            std::thread::scope(|s| {
                for w in 0..self.workers {
                    let (writer, failure, stop, gen_total, sv) = (&writer, &failure, &stop, &gen_total, &sv);
                    let (mem_cursor, blk_cursor) = (&mem_cursor, &blk_cursor);
                    s.spawn(move || {
                        if let Some(cpus) = &self.pin {
                            crate::topo::pin(cpus[w % cpus.len()]);
                        }
                        let frontier = frontier_ref;
                        let mut log = trace.logs[w].lock().unwrap();
                        let mut bufs = Bufs::default();
                        let mut succ: Vec<(u64, State, u8)> = Vec::new();
                        let (mut hv, mut hs) = (Vec::new(), Vec::new());
                        let mut sc = Scratch::default();
                        let mut enc: Vec<u8> = Vec::new();
                        let mut decoded: Vec<(u64, State)> = Vec::new();
                        let mut local_next: Vec<(u64, State)> = Vec::new();
                        // per variable: does the successor differ from its parent
                        let mut chg: Vec<bool> = Vec::new();
                        // this worker's graph log, and the node being expanded
                        let mut glog = glogs.logs[w].lock().unwrap();
                        let (mut node_edges, mut node_bits): (Vec<(u64, u128)>, Vec<u64>) = (Vec::new(), Vec::new());
                        let mut local_gen = 0u64;
                        // on a cluster: the successors bound for other nodes;
                        // those their owners have answered are new
                        let outgoing = std::cell::RefCell::new(self.net.as_ref().map(|n| crate::cluster::Outgoing::new(n, w, BATCH)));
                        let mut claimed: Vec<(usize, crate::cluster::Pending)> = Vec::new();
                        let wt0 = Instant::now();
                        let fail = |f: Failure| {
                            let mut g = failure.lock().unwrap();
                            if g.is_none() {
                                *g = Some(f);
                            }
                            if let Some(net) = &self.net {
                                net.raise_abort();
                            }
                            stop.store(true, Ordering::Relaxed);
                        };
                        // expand one state; Some(failure) stops the search.
                        // On a cluster, `claimed` instead: a successor found
                        // here before (below) that its owner, the node given,
                        // has answered is new (the other arguments unused)
                        // this worker's way into the seen set. On one machine it
                        // is held for a block of states at a time (below); on a
                        // cluster only while a state's successors are computed,
                        // as what follows may wait for another node
                        let mut acc = seen.access();
                        let cluster = self.net.is_some();
                        let mut handle = |pidx: u64, st: &[Value], claimed: Option<(usize, crate::cluster::Pending)>, acc: &mut store::Access<'_>| -> Option<Failure> {
                            if let Some((to, c)) = claimed {
                                // the rest of what a new successor found here
                                // goes through (below); then to its owner's queue
                                let idx = match log.append(meta, c.fp, c.pidx) {
                                    Ok(i) => i,
                                    Err(e) => return Some(Failure::Eval(e, None)),
                                };
                                chg.clear();
                                chg.extend((0..nvars).map(|i| (c.chg >> i.min(127)) & 1 != 0));
                                let held = self.holds(false, &c.st, Some(&chg), &mut bufs).and_then(|r| match r {
                                    None => self.always_ok(&c.st, &mut bufs),
                                    some => Ok(some),
                                });
                                return match held {
                                    Ok(None) => {
                                        outgoing.borrow_mut().as_mut().unwrap().send(self.net.as_ref().unwrap(), to, idx, c.st);
                                        None
                                    }
                                    Ok(Some(inv)) => Some(Failure::Invariant(inv, idx)),
                                    Err(e) => Some(Failure::Eval(e, Some(idx))),
                                };
                            }
                            succ.clear();
                            if cluster {
                                acc.hold();
                            }
                            let expanded = self.expand(st, acc, &mut bufs, &mut hv, &mut hs, &mut sc, &mut succ);
                            if cluster {
                                acc.release();
                            }
                            let (pfp, n) = match expanded {
                                Ok(r) => r,
                                Err(e) => return Some(Failure::Eval(e, Some(pidx))),
                            };
                            if n == 0 && self.p.check_deadlock {
                                return Some(Failure::Deadlock(pidx));
                            }
                            local_gen += n;
                            let (en, subs) = if graph && !self.fair.is_empty() {
                                match liveness::node_label(self.e, self.p, &self.fair, sv, st, &mut bufs) {
                                    Ok(l) => l,
                                    Err(e) => return Some(Failure::Eval(format!("evaluating fairness: {e}"), Some(pidx))),
                                }
                            } else {
                                (0, Vec::new())
                            };
                            node_edges.clear();
                            for (fp, s, done) in succ.drain(..) {
                                if keep_all {
                                    // `done` 1: `expand` found every step property true; 2: and
                                    // claimed the state in `seen` (it is new)
                                    for (pi, inst) in self.props.iter().enumerate().filter(|(_, i)| done == 0 && matches!(i.leaf, crate::eval::TProp::ActionBox(..))) {
                                        let ok = match self.e.step_prop(pi, st, &s) {
                                            Some(r) => r,
                                            None => liveness::step_ok(self.p, inst, st, &s, &mut bufs),
                                        };
                                        match ok {
                                            Ok(true) => {}
                                            Ok(false) => return Some(Failure::Step(inst.name.clone(), pidx, s.clone())),
                                            Err(e) => return Some(Failure::Eval(format!("evaluating {}: {e}", inst.name), Some(pidx))),
                                        }
                                    }
                                    if graph {
                                        let mask = if en == 0 { Ok(0) } else { liveness::edge_label(self.e, self.p, &self.fair, sv, en, &subs, st, &s, &mut bufs) };
                                        match mask {
                                            Ok(m) => node_edges.push((fp, m)),
                                            Err(e) => return Some(Failure::Eval(format!("evaluating fairness: {e}"), Some(pidx))),
                                        }
                                    }
                                }
                                chg.clear();
                                if !self.p.constraints.is_empty() {
                                    chg.extend(s.iter().zip(st).map(|(a, b)| !same(a, b)));
                                    match self.holds(true, &s, Some(&chg), &mut bufs) {
                                        Ok(None) => {}
                                        Ok(Some(_)) => continue,
                                        Err(e) => return Some(Failure::Eval(e, Some(pidx))),
                                    }
                                }
                                if let Some(net) = &self.net {
                                    let o = net.owner(fp);
                                    if o != net.me {
                                        // its owner decides whether it is new; if
                                        // it is, its invariants are checked here,
                                        // where its parent is known
                                        let chg = if nvars > 128 {
                                            u128::MAX
                                        } else {
                                            s.iter().zip(st).enumerate().fold(0, |m, (i, (a, b))| if same(a, b) { m } else { m | 1 << i })
                                        };
                                        outgoing.borrow_mut().as_mut().unwrap().push(net, o, crate::cluster::Pending { fp, pidx, chg, st: s });
                                        continue;
                                    }
                                }
                                match if done == 2 { Ok(true) } else { acc.insert(fp) } {
                                    Ok(true) => {}
                                    Ok(false) => continue,
                                    Err(e) => return Some(Failure::Eval(e, None)),
                                }
                                let idx = match log.append(meta, fp, pidx) {
                                    Ok(i) => i,
                                    Err(e) => return Some(Failure::Eval(e, None)),
                                };
                                if let Some(r) = &self.reference {
                                    if !r.contains(&fp) {
                                        return Some(Failure::Eval("state not in the reference run".into(), Some(idx)));
                                    }
                                }
                                if chg.is_empty() {
                                    chg.extend(s.iter().zip(st).map(|(a, b)| !same(a, b)));
                                }
                                let held = self.holds(false, &s, Some(&chg), &mut bufs).and_then(|r| match r {
                                    None => self.always_ok(&s, &mut bufs),
                                    some => Ok(some),
                                });
                                match held {
                                    Ok(None) => {
                                        local_next.push((idx, s));
                                        if local_next.len() >= batch {
                                            if let Err(e) = writer.push(&mut local_next, &mut enc) {
                                                return Some(Failure::Eval(e, None));
                                            }
                                        }
                                    }
                                    Ok(Some(inv)) => return Some(Failure::Invariant(inv, idx)),
                                    Err(e) => return Some(Failure::Eval(e, Some(idx))),
                                }
                            }
                            if graph {
                                // the node, expanded: its record on disk
                                if let Err(e) = liveness::node_bits(self.p, &self.props, &self.lay, st, &mut bufs, &mut node_bits) {
                                    return Some(Failure::Eval(format!("evaluating a liveness property: {e}"), Some(pidx)));
                                }
                                if let Err(e) = glog.append(meta, pidx, pfp, en, &node_bits, &node_edges) {
                                    return Some(Failure::Eval(e, None));
                                }
                            }
                            None
                        };
                        'outer: loop {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            // answers about the keys this worker asked, and states
                            // other nodes sent for this one's queue: between
                            // blocks, so they are not held up. Past its limit of
                            // successors unanswered (-ask-mem) the worker waits
                            // for answers before it expands more, so an owner slow
                            // to answer slows its askers instead of filling their
                            // memory (network threads never wait on workers, so
                            // the answers come)
                            if let Some(net) = &self.net {
                                let mut waited: Option<Instant> = None;
                                loop {
                                    if let Err(e) = outgoing.borrow_mut().as_mut().unwrap().answers(net, waited.is_some(), &mut claimed) {
                                        fail(Failure::Eval(e, None));
                                        break 'outer;
                                    }
                                    for c in claimed.drain(..) {
                                        if let Some(f) = handle(0, &[], Some(c), &mut acc) {
                                            fail(f);
                                            break 'outer;
                                        }
                                    }
                                    while let Some((block, n)) = net.try_frame() {
                                        if let Err(e) = writer.push_encoded(block, n) {
                                            fail(Failure::Eval(e, None));
                                            break 'outer;
                                        }
                                    }
                                    if stop.load(Ordering::Relaxed) || outgoing.borrow().as_ref().unwrap().held() <= net.ask_limit() {
                                        break;
                                    }
                                    waited.get_or_insert_with(Instant::now);
                                }
                                if let Some(t) = waited {
                                    net.waited_for_answers(t.elapsed());
                                }
                            }
                            // a block (up to BATCH states) at a time, from
                            // memory first, then from the file
                            let i = mem_cursor.fetch_add(1, Ordering::Relaxed);
                            if i < frontier.mem.len() {
                                decoded.clear();
                                if let Err(e) = frontier.read_mem(i, nvars, &mut decoded) {
                                    fail(Failure::Eval(e, None));
                                    break;
                                }
                                if !cluster {
                                    acc.hold();
                                }
                                for (pidx, st) in decoded.drain(..) {
                                    acc.poll();
                                    if let Some(f) = handle(pidx, &st, None, &mut acc) {
                                        fail(f);
                                        break 'outer;
                                    }
                                }
                                acc.release();
                                continue;
                            }
                            let b = blk_cursor.fetch_add(1, Ordering::Relaxed);
                            if b >= frontier.blocks.len() {
                                break;
                            }
                            decoded.clear();
                            if let Err(e) = frontier.read(&frontier.blocks[b], nvars, &mut decoded) {
                                fail(Failure::Eval(e, None));
                                break;
                            }
                            if !cluster {
                                acc.hold();
                            }
                            for (pidx, st) in decoded.drain(..) {
                                acc.poll();
                                if let Some(f) = handle(pidx, &st, None, &mut acc) {
                                    fail(f);
                                    break 'outer;
                                }
                            }
                            acc.release();
                        }
                        // (a failure leaves the loop with the block's hold)
                        acc.release();
                        if let Some(net) = &self.net {
                            // the rest of the keys to ask about, and every answer;
                            // what is new goes to its owner. Then this worker is
                            // done sending for the level.
                            outgoing.borrow_mut().as_mut().unwrap().ask_all(net);
                            while !stop.load(Ordering::Relaxed) && outgoing.borrow().as_ref().unwrap().waiting() {
                                if let Err(e) = outgoing.borrow_mut().as_mut().unwrap().answers(net, true, &mut claimed) {
                                    fail(Failure::Eval(e, None));
                                }
                                for c in claimed.drain(..) {
                                    if let Some(f) = handle(0, &[], Some(c), &mut acc) {
                                        fail(f);
                                        break;
                                    }
                                }
                            }
                            outgoing.borrow_mut().as_mut().unwrap().flush(net);
                            net.worker_done(self.workers, depth as u64);
                            // what the other nodes send until they are all done
                            // (after a failure, only drained)
                            while let Some((block, n)) = net.next_frame(depth as u64) {
                                if !stop.load(Ordering::Relaxed) {
                                    if let Err(e) = writer.push_encoded(block, n) {
                                        fail(Failure::Eval(e, None));
                                    }
                                }
                            }
                        }
                        busy.fetch_add(wt0.elapsed().as_nanos() as u64, Ordering::Relaxed);
                        gen_total.fetch_add(local_gen, Ordering::Relaxed);
                        if let Err(e) = writer.push(&mut local_next, &mut enc) {
                            fail(Failure::Eval(e, None));
                        }
                    });
                }
            });
            // TLAMC_LEVEL_PROFILE: per level, how busy the workers were
            if std::env::var_os("TLAMC_LEVEL_PROFILE").is_some() {
                let wall = lvl_t0.elapsed().as_secs_f64();
                eprintln!("level {depth}: {} states, wall {:.1} ms, workers busy {:.0}%", frontier.len(), wall * 1e3, busy_ns.load(Ordering::Relaxed) as f64 / 1e9 / (wall * self.workers as f64) * 100.0);
            }
            // the first spill: from here a key the Bloom filter can't rule
            // out is a read from disk (on a cluster, in the network thread
            // that answers the peers' asks)
            if !spilled && seen.spills.load(Ordering::Relaxed) > 0 {
                spilled = true;
                let who = self.net.as_ref().map_or(String::new(), |n| format!("node {}: ", n.me));
                eprintln!("tla-mc: {who}the seen set went past its memory (-fpmem) in level {depth}: its shards spill to the metadir from here, and a key the Bloom filter can't rule out is a read from disk");
            }
            if let Some(net) = &self.net {
                // every node reports the level; node 0 decides whether
                // there is another, and which failure, if any, stops it
                std::mem::replace(&mut frontier, writer.finish()).discard();
                let s = crate::cluster::Summary {
                    queued: frontier.len(),
                    on_disk: frontier.blocks.iter().map(|b| b.count).sum(),
                    generated: gen_total.load(Ordering::Relaxed),
                    distinct: seen.len() as u64,
                    spills: seen.spills.load(Ordering::Relaxed),
                };
                let ours = failure.lock().unwrap().take();
                match net.barrier(&s, ours) {
                    Ok(d) => {
                        *failure.lock().unwrap() = d.failure;
                        totals = Some(d.totals);
                        if !d.go {
                            break;
                        }
                        depth += 1;
                    }
                    Err(e) => {
                        *failure.lock().unwrap() = Some(Failure::Eval(e, None));
                        break;
                    }
                }
                if net.me == 0 && self.progress && last_report.elapsed().as_secs() >= 10 {
                    last_report = Instant::now();
                    let t = totals.as_ref().unwrap();
                    eprintln!(
                        "progress: depth {depth}, {} generated, {} distinct ({} fingerprint spills), {} on queue ({} on disk), {:.1}s ({} nodes)",
                        t.generated,
                        t.distinct,
                        t.spills,
                        t.queued,
                        t.on_disk,
                        t0.elapsed().as_secs_f64(),
                        net.n
                    );
                }
                continue;
            }
            if stop.load(Ordering::Relaxed) {
                break;
            }
            // TLAMC_STOP_AFTER_SECS: end the run at the first level boundary
            // past N seconds, with a normal exit (no verdict) — the sample
            // run of a profile-guided build (scripts/pgo-build.sh) writes its
            // profile only on a normal exit
            if let Some(n) = std::env::var("TLAMC_STOP_AFTER_SECS").ok().and_then(|v| v.parse::<u64>().ok()) {
                if t0.elapsed().as_secs() >= n {
                    eprintln!("TLAMC_STOP_AFTER_SECS={n}: stopped after level {depth} with no verdict");
                    std::process::exit(3);
                }
            }
            std::mem::replace(&mut frontier, writer.finish()).discard();
            if !frontier.is_empty() {
                depth += 1;
            }
            // Fail fast, as TLC does: check the properties on the graph of
            // the states expanded so far, each time it has doubled. Every
            // cycle there is a cycle of the final graph, and every node in
            // it has its final successors and enabledness, so a fair
            // counterexample found here is real; the final check still
            // runs for what this one cannot see yet.
            if graph && !frontier.is_empty() {
                if let Err(e) = glogs.flush_all(meta) {
                    *failure.lock().unwrap() = Some(Failure::Eval(e, None));
                    break;
                }
                let expanded = glogs.records() as usize;
                if expanded >= next_live_check {
                    next_live_check = expanded * 2;
                    if let Some(f) = self.check_liveness(glogs, meta, trace, &init_keys, true) {
                        *failure.lock().unwrap() = Some(f);
                        break;
                    }
                }
            }
            if self.progress && last_report.elapsed().as_secs() >= 10 {
                last_report = Instant::now();
                let on_disk: u64 = frontier.blocks.iter().map(|b| b.count).sum();
                eprintln!(
                    "progress: depth {depth}, {} generated, {} distinct ({} fingerprint spills), {} on queue ({on_disk} on disk), {:.1}s",
                    gen_total.load(Ordering::Relaxed),
                    seen.len(),
                    seen.spills.load(Ordering::Relaxed),
                    frontier.len(),
                    t0.elapsed().as_secs_f64()
                );
            }
        }
        let mut failure = failure.into_inner().unwrap();
        let generated = gen_total.load(Ordering::Relaxed);
        drop(frontier);
        if let Some(t) = totals {
            return (Outcome { generated: t.generated, distinct: t.distinct as usize, depth, failure: None }, failure);
        }
        if failure.is_none() && graph {
            if self.progress {
                eprintln!("liveness: checking {} property instances under {} fairness instances", self.props.iter().filter(|i| liveness::is_graph_leaf(i.leaf)).count(), self.fair.len());
            }
            failure = match glogs.flush_all(meta) {
                Ok(()) => self.check_liveness(glogs, meta, trace, &init_keys, false),
                Err(e) => Some(Failure::Eval(e, None)),
            };
        }
        done(generated, depth, failure)
    }

    /// Walk parent fingerprints back to an initial state, then replay
    /// forward, regenerating each state from its predecessor.
    fn show(&self, i: usize, st: &[Value]) {
        println!("State {}:", i + 1);
        for (n, v) in self.p.vars.iter().zip(st.iter()) {
            println!("/\\ {n} = {v}");
        }
        println!();
    }

    /// `partial`: the logs hold only the states expanded so far. The
    /// graph is loaded from them; a counterexample's states are rebuilt
    /// from the trace logs, since the graph keeps none.
    fn check_liveness(&self, glogs: &GraphLogs, meta: &Meta, trace: &Trace, init_keys: &[u64], partial: bool) -> Option<Failure> {
        let t0 = Instant::now();
        let g = match Graph::load(glogs, meta, self.lay.words, self.workers) {
            Ok(g) => g,
            Err(e) => return Some(Failure::Eval(format!("loading the liveness graph: {e}"), None)),
        };
        if self.progress && !partial {
            eprintln!("liveness: graph of {} nodes loaded in {:.1}s", g.len(), t0.elapsed().as_secs_f64());
        }
        let inits: Vec<u32> = init_keys.iter().filter_map(|&k| g.index(k)).collect();
        for (i, inst) in self.props.iter().enumerate() {
            let Some(base) = self.lay.base[i] else { continue };
            match liveness::check_leaf(&g, inst, base, self.lay.guard[i], &self.fair, &inits) {
                Ok(None) => {}
                Ok(Some(l)) => {
                    let env: Vec<String> = inst.env.iter().map(|(_, v)| v.to_string()).collect();
                    // TLC's own line, which the gates match; then which one
                    println!("Error: Temporal properties were violated.");
                    println!(
                        "Error: Temporal property {}{} is violated.",
                        inst.name,
                        if env.is_empty() { String::new() } else { format!(" (for {})", env.join(", ")) }
                    );
                    let nodes: Vec<u32> = l.prefix.iter().chain(l.cycle.iter().skip(1)).copied().collect();
                    for (i, &u) in nodes.iter().enumerate() {
                        match self.state_at(trace, g.tidx[u as usize]) {
                            Some(st) => self.show(i, &st),
                            None => println!("State {}: (could not rebuild it from the trace)\n", i + 1),
                        }
                    }
                    let base = l.prefix.len();
                    if l.cycle.len() == 1 {
                        println!("State {}: Stuttering", base + 1);
                    } else {
                        println!("Back to state {base}.");
                    }
                    return Some(Failure::Liveness(inst.name.clone()));
                }
                Err(e) => return Some(Failure::Eval(format!("evaluating {}: {e}", inst.name), None)),
            }
        }
        if self.progress {
            if partial {
                eprintln!("liveness: {} expanded states checked, no violation yet ({:.1}s)", g.len(), t0.elapsed().as_secs_f64());
            } else {
                eprintln!("liveness: all properties checked in {:.1}s", t0.elapsed().as_secs_f64());
            }
        }
        None
    }

    /// The states from an initial state to the one at trace index `idx`,
    /// replayed from the fingerprints the trace logs keep.
    fn replay(&self, trace: &Trace, idx: u64) -> Result<Vec<State>, String> {
        let chain = match &self.net {
            // a cluster's parents are on the nodes that own them
            Some(net) => Trace::chain_with(idx, |i| net.trace_get(trace, i))?,
            None => trace.chain(idx)?,
        };
        let mut bufs = Bufs::default();
        let inits = self.init_states(&mut bufs)?;
        let mut st = inits.into_iter().find(|s| self.fp(s) == chain[0]).ok_or("could not replay the trace")?;
        let mut out = vec![st.clone()];
        for want in chain.iter().skip(1) {
            let mut succ = Vec::new();
            self.successors(&st, &mut bufs, &mut succ)?;
            st = succ.into_iter().find(|s| self.fp(s) == *want).ok_or("could not replay the trace")?;
            out.push(st.clone());
        }
        Ok(out)
    }

    fn state_at(&self, trace: &Trace, idx: u64) -> Option<State> {
        self.replay(trace, idx).ok().and_then(|v| v.into_iter().last())
    }

    fn print_trace(&self, trace: &Trace, idx: u64) -> usize {
        match self.replay(trace, idx) {
            Ok(states) => {
                for (i, st) in states.iter().enumerate() {
                    self.show(i, st);
                }
                states.len()
            }
            Err(e) => {
                eprintln!("({e})");
                0
            }
        }
    }

}
