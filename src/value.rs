//! Values. Every compound value is canonical, so structural equality is
//! TLA+ equality and one hash is one fingerprint. The canonical order is
//! TLC's own `compareTo` order — strings and model values are interned in
//! TLC's token order for exactly this — so a set iterates, and a SYMMETRY
//! representative is chosen, the way TLC does it:
//!  - sets are sorted and deduplicated;
//!  - a function whose domain is 1..n (including the empty function) is a
//!    `Seq`, so `<<a, b>>` = `[i \in 1..2 |-> ...]` holds structurally;
//!  - records are functions from interned strings.
//! Infinite or large sets (`Nat`, `[S -> T]`, `SUBSET S`) stay `Lazy` until
//! something enumerates them; membership never needs to.

use std::cmp::Ordering;
use std::fmt;
use std::sync::{Arc, OnceLock};

pub type R<T> = Result<T, String>;

#[derive(Clone)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Str(u32),
    Model(u32),
    Set(Arc<[Value]>),
    Seq(Arc<[Value]>),
    Func(Arc<Func>),
    Lazy(Arc<Lazy>),
}

pub struct Func {
    /// Shared: EXCEPT changes values, never the domain.
    pub keys: Arc<[Value]>,
    pub vals: Box<[Value]>,
    /// This function's hash once it has been asked for, 0 before (see
    /// `Value::hash`). Whatever changes an entry in place (`Value::update`)
    /// puts it back to 0.
    h: std::sync::atomic::AtomicU64,
}

impl Func {
    pub fn new(keys: Arc<[Value]>, vals: Box<[Value]>) -> Func {
        Func { keys, vals, h: std::sync::atomic::AtomicU64::new(0) }
    }
}

pub enum Lazy {
    Nat,
    Int,
    Strings,
    Subset(Value),
    FuncSet(Value, Value),
    RecSet(Box<[(u32, Value)]>),
    Product(Box<[Value]>),
    SeqOf(Value),
}

/// A finite set's elements (see `Value::elems_ref`).
pub enum Elems<'a> {
    Borrowed(&'a [Value]),
    Owned(Arc<[Value]>),
}

impl std::ops::Deref for Elems<'_> {
    type Target = [Value];

    fn deref(&self) -> &[Value] {
        match self {
            Elems::Borrowed(s) => s,
            Elems::Owned(s) => s,
        }
    }
}

/// The fields a record has before `r.field` keeps a hint of where one is
/// (`Value::field_hinted`).
pub const HINTED: usize = 8;

// ---- interned names -----------------------------------------------------

/// Strings and model-value names, frozen before checking starts.
pub static NAMES: OnceLock<Vec<String>> = OnceLock::new();

pub fn name(id: u32) -> &'static str {
    NAMES.get().map(|n| n[id as usize].as_str()).unwrap_or("?")
}

// ---- construction -------------------------------------------------------

pub fn empty_set() -> Value {
    Value::Set(Arc::from([]))
}

impl Value {
    /// A copy that shares no reference-counted node with `self`. A value
    /// every worker reads (a constant) costs an atomic increment and
    /// decrement on ONE shared count per clone, and with many workers that
    /// cache line moves between cores on every one; a worker holding its
    /// own copy touches only counts no other core does.
    pub fn deep_clone(&self) -> Value {
        let many = |xs: &[Value]| xs.iter().map(Value::deep_clone).collect::<Vec<_>>();
        match self {
            Value::Bool(_) | Value::Int(_) | Value::Str(_) | Value::Model(_) => self.clone(),
            Value::Set(xs) => Value::Set(many(xs).into()),
            Value::Seq(xs) => Value::Seq(many(xs).into()),
            Value::Func(f) => Value::Func(Arc::new(Func::new(many(&f.keys).into(), many(&f.vals).into()))),
            Value::Lazy(l) => Value::Lazy(Arc::new(match &**l {
                Lazy::Nat => Lazy::Nat,
                Lazy::Int => Lazy::Int,
                Lazy::Strings => Lazy::Strings,
                Lazy::Subset(a) => Lazy::Subset(a.deep_clone()),
                Lazy::FuncSet(a, b) => Lazy::FuncSet(a.deep_clone(), b.deep_clone()),
                Lazy::RecSet(fs) => Lazy::RecSet(fs.iter().map(|(k, x)| (*k, x.deep_clone())).collect()),
                Lazy::Product(xs) => Lazy::Product(many(xs).into()),
                Lazy::SeqOf(a) => Lazy::SeqOf(a.deep_clone()),
            })),
        }
    }

    fn tag(&self) -> u8 {
        match self {
            // A model value is below every other kind, as in TLC.
            Value::Model(_) => 0,
            Value::Bool(_) => 1,
            Value::Int(_) => 2,
            Value::Str(_) => 3,
            Value::Set(_) => 4,
            Value::Seq(_) => 5,
            Value::Func(_) => 6,
            Value::Lazy(_) => 7,
        }
    }

    /// A set from arbitrary elements: normalizes lazies, sorts, dedups.
    pub fn set(mut v: Vec<Value>) -> R<Value> {
        for x in v.iter_mut() {
            if let Value::Lazy(_) = x {
                *x = x.materialize()?;
            }
        }
        v.sort_unstable();
        v.dedup();
        Ok(Value::Set(Arc::from(v)))
    }

    /// A set from elements already sorted and unique.
    pub fn set_sorted(v: Vec<Value>) -> Value {
        debug_assert!(v.windows(2).all(|w| w[0] < w[1]));
        Value::Set(Arc::from(v))
    }

    /// A function from (key, value) pairs; the first binding of a key wins.
    pub fn func(mut pairs: Vec<(Value, Value)>) -> R<Value> {
        for (k, v) in pairs.iter_mut() {
            if let Value::Lazy(_) = k {
                *k = k.materialize()?;
            }
            if let Value::Lazy(_) = v {
                *v = v.materialize()?;
            }
        }
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        pairs.dedup_by(|b, a| a.0 == b.0);
        Ok(Self::func_sorted(pairs))
    }

    pub fn func_sorted(pairs: Vec<(Value, Value)>) -> Value {
        let is_seq = pairs.iter().enumerate().all(|(i, (k, _))| matches!(k, Value::Int(n) if *n == i as i64 + 1));
        if is_seq {
            return Value::Seq(pairs.into_iter().map(|(_, v)| v).collect());
        }
        let (keys, vals): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
        Value::Func(Arc::new(Func::new(keys.into(), vals.into())))
    }

    /// `[x \in S |-> ...]`: the function over a set's elements, with the
    /// values in their order. A set keeps its elements sorted and unique, as
    /// a function keeps its keys: they are the function's keys as they are,
    /// with no copy, sort or search for a key given twice. Over 1..n (and
    /// over no element) it is a sequence.
    pub fn func_over(keys: Arc<[Value]>, vals: Vec<Value>) -> Value {
        debug_assert_eq!(keys.len(), vals.len());
        let n = keys.len();
        // sorted and unique from 1 to n in n elements: 1..n (integers sort together)
        if n == 0 || (matches!(keys[0], Value::Int(1)) && matches!(keys[n - 1], Value::Int(m) if m == n as i64)) {
            return Value::Seq(vals.into());
        }
        Value::Func(Arc::new(Func::new(keys, vals.into())))
    }

    /// Stored values (state variables, set elements) are never lazy.
    pub fn normalized(self) -> R<Value> {
        match self {
            Value::Lazy(_) => self.materialize(),
            v => Ok(v),
        }
    }

    // ---- accessors ------------------------------------------------------

    pub fn as_bool(&self) -> R<bool> {
        match self {
            Value::Bool(b) => Ok(*b),
            v => Err(format!("expected a boolean, got {v}")),
        }
    }

    pub fn as_int(&self) -> R<i64> {
        match self {
            Value::Int(n) => Ok(*n),
            v => Err(format!("expected an integer, got {v}")),
        }
    }

    /// The elements of a finite set, enumerating a lazy one.
    pub fn elems(&self) -> R<Arc<[Value]>> {
        match self {
            Value::Set(s) => Ok(s.clone()),
            Value::Lazy(_) => match self.materialize()? {
                Value::Set(s) => Ok(s),
                _ => unreachable!(),
            },
            v => Err(format!("expected a set, got {v}")),
        }
    }

    /// `elems()`, borrowing a set's elements instead of taking a reference
    /// to them.
    pub fn elems_ref(&self) -> R<Elems<'_>> {
        match self {
            Value::Set(s) => Ok(Elems::Borrowed(s)),
            _ => self.elems().map(Elems::Owned),
        }
    }

    /// How many elements a lazy set has, when it is finite (None: infinite,
    /// or not a lazy set).
    pub fn lazy_size(&self) -> Option<u128> {
        let Value::Lazy(l) = self else { return None };
        let len = |v: &Value| -> Option<u128> {
            match v {
                Value::Lazy(_) => v.lazy_size(),
                _ => v.elems().ok().map(|e| e.len() as u128),
            }
        };
        match &**l {
            Lazy::Nat | Lazy::Int | Lazy::Strings | Lazy::SeqOf(_) => None,
            Lazy::Subset(s) => {
                let n = len(s)?;
                if n >= 64 { None } else { Some(1u128 << n) }
            }
            Lazy::FuncSet(d, r) => {
                let (n, m) = (len(d)?, len(r)?);
                m.checked_pow(u32::try_from(n).ok()?)
            }
            Lazy::RecSet(fs) => fs.iter().try_fold(1u128, |acc, (_, v)| acc.checked_mul(len(v)?)),
            Lazy::Product(sets) => sets.iter().try_fold(1u128, |acc, v| acc.checked_mul(len(v)?)),
        }
    }

    pub fn materialize(&self) -> R<Value> {
        let Value::Lazy(l) = self else { return Ok(self.clone()) };
        Ok(match &**l {
            Lazy::Nat | Lazy::Int | Lazy::Strings | Lazy::SeqOf(_) => {
                return Err(format!("cannot enumerate the infinite set {self}"));
            }
            Lazy::Subset(s) => {
                let base = s.elems()?;
                if base.len() > 24 {
                    return Err("SUBSET of a set larger than 24 elements".into());
                }
                let mut out = Vec::with_capacity(1 << base.len());
                for mask in 0u32..(1 << base.len()) {
                    let sub: Vec<Value> =
                        (0..base.len()).filter(|i| mask & (1 << i) != 0).map(|i| base[i].clone()).collect();
                    out.push(Value::set_sorted(sub));
                }
                return Value::set(out);
            }
            Lazy::FuncSet(d, r) => {
                let dom = d.elems()?;
                let rng = r.elems()?;
                let mut out = Vec::new();
                let mut idx = vec![0usize; dom.len()];
                if rng.is_empty() && !dom.is_empty() {
                    return Ok(empty_set());
                }
                loop {
                    // every function of the set over the one domain, not a copy each
                    out.push(Value::func_over(dom.clone(), idx.iter().map(|&i| rng[i].clone()).collect()));
                    // odometer
                    let mut p = dom.len();
                    loop {
                        if p == 0 {
                            return Value::set(out);
                        }
                        p -= 1;
                        idx[p] += 1;
                        if idx[p] < rng.len() {
                            break;
                        }
                        idx[p] = 0;
                    }
                }
            }
            Lazy::RecSet(fields) => {
                let sets: Vec<Arc<[Value]>> = fields.iter().map(|(_, s)| s.elems()).collect::<R<_>>()?;
                let mut out = Vec::new();
                // every record of the set with the one array of field names
                // (sorted, as `RecSet` keeps them), not a copy each
                let keys: Arc<[Value]> = fields.iter().map(|(f, _)| Value::Str(*f)).collect();
                product(&sets, &mut Vec::new(), &mut |vals| out.push(Value::func_over(keys.clone(), vals.to_vec())));
                Value::set(out)?
            }
            Lazy::Product(sets) => {
                let sets: Vec<Arc<[Value]>> = sets.iter().map(|s| s.elems()).collect::<R<_>>()?;
                let mut out = Vec::new();
                product(&sets, &mut Vec::new(), &mut |vals| out.push(Value::Seq(vals.iter().cloned().collect())));
                Value::set(out)?
            }
        })
    }

    /// A scalar's place in `Ord` as (kind, payload), comparable inline.
    #[inline(always)]
    fn scalar_key(&self) -> Option<(u8, i64)> {
        match self {
            Value::Model(s) => Some((0, *s as i64)),
            Value::Bool(b) => Some((1, *b as i64)),
            Value::Int(n) => Some((2, *n)),
            Value::Str(s) => Some((3, *s as i64)),
            _ => None,
        }
    }

    /// `x` in `sorted` when it sits where a run of consecutive model values
    /// or integers puts it. A domain is nearly always consecutive model
    /// values (the processes), consecutive integers, or both: model values
    /// sort first and integers after them.
    #[inline(always)]
    fn guess(sorted: &[Value], x: &Value) -> Option<usize> {
        match (x, sorted.first(), sorted.last()) {
            (Value::Model(a), Some(Value::Model(b)), _) => {
                let i = a.wrapping_sub(*b) as usize;
                matches!(sorted.get(i), Some(Value::Model(c)) if c == a).then_some(i)
            }
            (Value::Int(a), _, Some(Value::Int(b))) => {
                let i = (sorted.len() - 1).wrapping_sub(b.wrapping_sub(*a) as usize);
                matches!(sorted.get(i), Some(Value::Int(c)) if c == a).then_some(i)
            }
            _ => None,
        }
    }

    /// `x` in sorted, unique values (a set's elements, a function's keys).
    /// Most are scalars, compared inline instead of through `Ord::cmp`;
    /// any other kind sorts after every scalar.
    #[inline]
    fn find(sorted: &[Value], x: &Value) -> Option<usize> {
        if let Some(i) = Value::guess(sorted, x) {
            return Some(i);
        }
        // A run of up to SCAN values (a function over the processes, mixing
        // model values and integers): a scan for the one equal scalar, its
        // kind fixed, rather than a search that dispatches on every probe's
        // kind and branches unpredictably.
        const SCAN: usize = 16;
        if sorted.len() <= SCAN {
            let at = match x {
                Value::Model(a) => sorted.iter().position(|k| matches!(k, Value::Model(b) if b == a)),
                Value::Int(a) => sorted.iter().position(|k| matches!(k, Value::Int(b) if b == a)),
                Value::Str(a) => sorted.iter().position(|k| matches!(k, Value::Str(b) if b == a)),
                Value::Bool(a) => sorted.iter().position(|k| matches!(k, Value::Bool(b) if b == a)),
                _ => return sorted.binary_search(x).ok(),
            };
            return at;
        }
        match x.scalar_key() {
            Some(sx) => sorted
                .binary_search_by(|k| match k.scalar_key() {
                    Some(sk) => sk.cmp(&sx),
                    None => Ordering::Greater,
                })
                .ok(),
            None => sorted.binary_search(x).ok(),
        }
    }

    pub fn contains(&self, x: &Value) -> R<bool> {
        match self {
            Value::Set(s) => Ok(Value::find(s, x).is_some()),
            Value::Lazy(l) => match &**l {
                Lazy::Nat => Ok(matches!(x, Value::Int(n) if *n >= 0)),
                Lazy::Int => Ok(matches!(x, Value::Int(_))),
                Lazy::Strings => Ok(matches!(x, Value::Str(_))),
                Lazy::Subset(s) => match x {
                    Value::Set(xs) => {
                        for e in xs.iter() {
                            if !s.contains(e)? {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    }
                    _ => Ok(false),
                },
                Lazy::SeqOf(s) => match x {
                    Value::Seq(xs) => {
                        for e in xs.iter() {
                            if !s.contains(e)? {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    }
                    _ => Ok(false),
                },
                Lazy::FuncSet(d, r) => {
                    let dom = d.elems()?;
                    let ok_dom = match x {
                        Value::Seq(xs) => {
                            dom.len() == xs.len()
                                && dom.iter().enumerate().all(|(i, k)| matches!(k, Value::Int(n) if *n == i as i64 + 1))
                        }
                        Value::Func(f) => *f.keys == *dom,
                        _ => false,
                    };
                    if !ok_dom {
                        return Ok(false);
                    }
                    let vals: &[Value] = match x {
                        Value::Seq(xs) => xs,
                        Value::Func(f) => &f.vals,
                        _ => unreachable!(),
                    };
                    for v in vals {
                        if !r.contains(v)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                Lazy::RecSet(fields) => match x {
                    Value::Func(f) if f.keys.len() == fields.len() => {
                        // fields are sorted by string id, as record keys are
                        for ((fk, fs), (k, v)) in fields.iter().zip(f.keys.iter().zip(f.vals.iter())) {
                            if !matches!(k, Value::Str(s) if s == fk) || !fs.contains(v)? {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    }
                    _ => Ok(false),
                },
                Lazy::Product(sets) => match x {
                    Value::Seq(xs) if xs.len() == sets.len() => {
                        for (s, e) in sets.iter().zip(xs.iter()) {
                            if !s.contains(e)? {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    }
                    _ => Ok(false),
                },
            },
            v => Err(format!("\\in applied to a non-set {v}")),
        }
    }

    /// `f[x]` without cloning f's other values. Inline only for the common
    /// cases (see `guess()`), the rest a call.
    #[inline(always)]
    pub fn apply_ref(&self, x: &Value) -> R<&Value> {
        match (self, x) {
            (Value::Func(f), _) => {
                if let Some(i) = Value::guess(&f.keys, x) {
                    return Ok(&f.vals[i]);
                }
            }
            (Value::Seq(s), Value::Int(i)) if *i >= 1 && (*i as usize) <= s.len() => return Ok(&s[*i as usize - 1]),
            _ => {}
        }
        self.apply_slow(x)
    }

    #[inline(never)]
    fn apply_slow(&self, x: &Value) -> R<&Value> {
        match self {
            Value::Seq(s) => {
                if let Value::Int(i) = x {
                    if *i >= 1 && (*i as usize) <= s.len() {
                        return Ok(&s[*i as usize - 1]);
                    }
                }
                Err(format!("{x} is not in the domain of {self}"))
            }
            Value::Func(f) => match Value::find(&f.keys, x) {
                Some(i) => Ok(&f.vals[i]),
                None => Err(format!("{x} is not in the domain of {self}")),
            },
            _ => Err(format!("applying a non-function {self}")),
        }
    }

    /// `r.field`, looked for first where this place in the spec last found
    /// it among a record's names (`hint`, a generated checker's, one per
    /// `r.field` it compiles and per worker: `codegen::rt::G::h`). The names
    /// were searched one by one each time: with a record of forty fields,
    /// 13% of a worker's time (LeanImmutableSyncQueueShippedInvs, whose VIEW
    /// reads 38 of them, 2026-12-12). A record of another shape is searched,
    /// and the place it had there is the next one tried.
    ///
    /// A record of up to `HINTED` fields is searched as before: the search
    /// is a comparison or two, and one place in a spec often reads records
    /// of several shapes (the messages of a protocol, their `type` at a
    /// different place in each), where the hint would miss and be written
    /// again each time (FlintReplicationBounceRaceFixed: 2% slower with a
    /// hint for every record).
    ///
    /// `hints[site]` is this place's hint: looked up only for a record wide
    /// enough to have one, so that a small record costs what it did.
    #[inline(always)]
    pub fn field_hinted(&self, id: u32, hints: &[std::sync::atomic::AtomicU32], site: usize) -> R<&Value> {
        if let Value::Func(f) = self {
            if f.keys.len() > HINTED {
                let hint = &hints[site];
                let at = hint.load(std::sync::atomic::Ordering::Relaxed) as usize;
                if matches!(f.keys.get(at), Some(Value::Str(s)) if *s == id) {
                    return Ok(&f.vals[at]);
                }
                return self.field_searched(id, hint);
            }
        }
        self.field_ref(id)
    }

    #[inline(never)]
    fn field_searched(&self, id: u32, hint: &std::sync::atomic::AtomicU32) -> R<&Value> {
        if let Value::Func(f) = self {
            if let Some(at) = f.keys.iter().position(|k| matches!(k, Value::Str(s) if *s == id)) {
                hint.store(at as u32, std::sync::atomic::Ordering::Relaxed);
                return Ok(&f.vals[at]);
            }
        }
        Err(format!("{self} has no field {}", name(id)))
    }

    #[inline]
    pub fn field_ref(&self, id: u32) -> R<&Value> {
        if let Value::Func(f) = self {
            for (k, v) in f.keys.iter().zip(f.vals.iter()) {
                if matches!(k, Value::Str(s) if *s == id) {
                    return Ok(v);
                }
            }
        }
        Err(format!("{self} has no field {}", name(id)))
    }

    /// Function application `f[x]`.
    pub fn apply(&self, x: &Value) -> R<Value> {
        match self {
            Value::Seq(s) => {
                if let Value::Int(i) = x {
                    if *i >= 1 && (*i as usize) <= s.len() {
                        return Ok(s[*i as usize - 1].clone());
                    }
                }
                Err(format!("{x} is not in the domain of {self}"))
            }
            Value::Func(f) => match Value::find(&f.keys, x) {
                Some(i) => Ok(f.vals[i].clone()),
                None => Err(format!("{x} is not in the domain of {self}")),
            },
            _ => Err(format!("applying a non-function {self}")),
        }
    }

    pub fn field(&self, id: u32) -> R<Value> {
        match self {
            Value::Func(f) => {
                // Record keys are few: a linear scan beats binary search.
                for (k, v) in f.keys.iter().zip(f.vals.iter()) {
                    if let Value::Str(s) = k {
                        if *s == id {
                            return Ok(v.clone());
                        }
                    }
                }
                Err(format!("record {self} has no field {}", name(id)))
            }
            _ => Err(format!("field .{} of a non-record {self}", name(id))),
        }
    }

    pub fn domain(&self) -> R<Value> {
        match self {
            Value::Seq(s) => Ok(Value::set_sorted((1..=s.len() as i64).map(Value::Int).collect())),
            // the keys are sorted and unique: the domain shares them
            Value::Func(f) => Ok(Value::Set(f.keys.clone())),
            _ => Err(format!("DOMAIN of a non-function {self}")),
        }
    }

    /// `[f EXCEPT ![k] = v]` for one key; a key outside the domain leaves
    /// f unchanged, as in TLA+.
    pub fn except(&self, k: &Value, v: Value) -> R<Value> {
        match self {
            Value::Seq(s) => {
                if let Value::Int(i) = k {
                    if *i >= 1 && (*i as usize) <= s.len() {
                        let mut n: Vec<Value> = s.to_vec();
                        n[*i as usize - 1] = v;
                        return Ok(Value::Seq(n.into()));
                    }
                }
                Ok(self.clone())
            }
            Value::Func(f) => match Value::find(&f.keys, k) {
                Some(i) => {
                    let mut vals = f.vals.clone();
                    vals[i] = v;
                    Ok(Value::Func(Arc::new(Func::new(f.keys.clone(), vals))))
                }
                None => Ok(self.clone()),
            },
            _ => Err(format!("EXCEPT on a non-function {self}")),
        }
    }

    /// `[f EXCEPT ![k] = g(f[k])]`, `g` given f[k] by value. When nothing
    /// else holds f's function or sequence (an EXCEPT's later clauses, and
    /// every level below the first that copied), the entry is replaced in
    /// place: `except` would copy all of f to change one entry. A key
    /// outside the domain leaves f unchanged, as in TLA+.
    pub fn update(mut self, k: &Value, g: impl FnOnce(Value) -> R<Value>) -> R<Value> {
        let slot = match &mut self {
            Value::Func(f) => Arc::get_mut(f).and_then(|f| {
                let i = Value::find(&f.keys, k)?;
                // the entry changes where it is: a hash kept here is the old one's
                *f.h.get_mut() = 0;
                Some(&mut f.vals[i])
            }),
            Value::Seq(s) => match k {
                Value::Int(i) if *i >= 1 && (*i as usize) <= s.len() => Arc::get_mut(s).map(|s| &mut s[*i as usize - 1]),
                _ => None,
            },
            _ => None,
        };
        if let Some(slot) = slot {
            let old = std::mem::replace(slot, Value::Bool(false));
            *slot = g(old)?.normalized()?;
            return Ok(self);
        }
        let Ok(old) = self.apply(k) else { return Ok(self) };
        let new = g(old)?.normalized()?;
        self.except(k, new)
    }

    pub fn pairs(&self) -> R<Vec<(Value, Value)>> {
        match self {
            Value::Seq(s) => Ok(s.iter().enumerate().map(|(i, v)| (Value::Int(i as i64 + 1), v.clone())).collect()),
            Value::Func(f) => Ok(f.keys.iter().cloned().zip(f.vals.iter().cloned()).collect()),
            _ => Err(format!("expected a function, got {self}")),
        }
    }

    /// The image of this value under a permutation of model values
    /// (`p[id]` is where model value `id` goes). Sets and function domains
    /// are re-sorted, since renaming can change their order.
    pub fn permute(&self, p: &[u32]) -> Value {
        self.permute_opt(p).unwrap_or_else(|| self.clone())
    }

    /// Like `permute`, but None when the value contains no model value the
    /// permutation moves — the common case, and then nothing is copied.
    pub fn permute_opt(&self, p: &[u32]) -> Option<Value> {
        self.permute_node(p)
    }

    /// Does the permutation move any model value inside this value?
    pub fn moves(&self, p: &[u32]) -> bool {
        match self {
            Value::Model(m) => p[*m as usize] != *m,
            Value::Bool(_) | Value::Int(_) | Value::Str(_) => false,
            Value::Set(xs) | Value::Seq(xs) => xs.iter().any(|x| x.moves(p)),
            Value::Func(f) => f.keys.iter().chain(f.vals.iter()).any(|x| x.moves(p)),
            Value::Lazy(_) => true,
        }
    }

    /// For a function whose key set the permutation maps onto itself (as
    /// `[Paths -> X]` under Permutations(Paths)), the image's i-th entry is
    /// (keys[i], permute(vals[j])) where keys[j] = inverse(keys[i]). None
    /// when that preimage is not a key: the key set is not closed.
    #[inline]
    fn preimage(f: &Func, i: usize, p: &[u32], inv: &[u32]) -> Option<usize> {
        match &f.keys[i] {
            Value::Model(m) => {
                let pre = inv[*m as usize];
                if pre == *m {
                    return Some(i);
                }
                f.keys.binary_search(&Value::Model(pre)).ok()
            }
            k if !k.moves(p) => Some(i),
            _ => None,
        }
    }

    /// `self.permute(p).cmp(other)`, without building the permuted copy
    /// wherever the image's element order can be known in place.
    pub fn cmp_perm_with(&self, other: &Value, p: &[u32], inv: &[u32]) -> Ordering {
        match (self, other) {
            (Value::Model(m), Value::Model(o)) => p[*m as usize].cmp(o),
            (Value::Bool(_) | Value::Int(_) | Value::Str(_), _) => self.cmp(other),
            (Value::Seq(xs), Value::Seq(ys)) => xs.len().cmp(&ys.len()).then_with(|| {
                xs.iter().zip(ys.iter()).map(|(x, y)| x.cmp_perm_with(y, p, inv)).find(|c| c.is_ne()).unwrap_or(Ordering::Equal)
            }),
            (Value::Func(f), Value::Func(g)) => {
                if f.keys.len() != g.keys.len() {
                    return f.keys.len().cmp(&g.keys.len());
                }
                if (0..f.keys.len()).any(|i| Self::preimage(f, i, p, inv).is_none()) {
                    return self.permute(p).cmp(other);
                }
                for i in 0..f.keys.len() {
                    let j = Self::preimage(f, i, p, inv).unwrap();
                    // the image's i-th key is keys[i] itself: the key set is closed
                    let c = f.keys[i].cmp(&g.keys[i]).then_with(|| f.vals[j].cmp_perm_with(&g.vals[i], p, inv));
                    if c.is_ne() {
                        return c;
                    }
                }
                Ordering::Equal
            }
            (Value::Set(_), _) if !self.moves(p) => self.cmp(other),
            _ => self.permute(p).cmp(other),
        }
    }

    /// `self.permute(p).cmp(self)`.
    pub fn cmp_perm(&self, p: &[u32], inv: &[u32]) -> Ordering {
        self.cmp_perm_with(self, p, inv)
    }

    /// `self.permute(p).hash()`, without building the copy wherever the
    /// image's element order can be known in place (the hash is
    /// compositional).
    pub fn hash_perm(&self, p: &[u32], inv: &[u32]) -> u64 {
        match self {
            Value::Model(m) => scalar(0x40 | ((p[*m as usize] as u64) << 8)),
            Value::Bool(_) | Value::Int(_) | Value::Str(_) => self.hash(),
            Value::Seq(xs) => {
                let mut h = scalar(0x60 | ((xs.len() as u64) << 8));
                xs.iter().for_each(|x| mix(&mut h, x.hash_perm(p, inv)));
                h
            }
            Value::Func(f) => {
                let mut h = scalar(0x70 | ((f.keys.len() as u64) << 8));
                for i in 0..f.keys.len() {
                    let Some(j) = Self::preimage(f, i, p, inv) else { return self.permute(p).hash() };
                    mix(&mut h, f.keys[i].hash());
                    mix(&mut h, f.vals[j].hash_perm(p, inv));
                }
                h
            }
            Value::Set(_) if !self.moves(p) => self.hash(),
            _ => self.permute(p).hash(),
        }
    }

    fn permute_node(&self, p: &[u32]) -> Option<Value> {
        match self {
            Value::Model(m) => {
                let to = p[*m as usize];
                if to == *m { None } else { Some(Value::Model(to)) }
            }
            Value::Bool(_) | Value::Int(_) | Value::Str(_) => None,
            Value::Set(xs) | Value::Seq(xs) => {
                let mut out: Option<Vec<Value>> = None;
                for (i, x) in xs.iter().enumerate() {
                    if let Some(y) = x.permute_opt(p) {
                        out.get_or_insert_with(|| xs[..i].to_vec()).push(y);
                    } else if let Some(o) = out.as_mut() {
                        o.push(x.clone());
                    }
                }
                let v = out?;
                Some(match self {
                    Value::Set(_) => Value::set(v).expect("normalized values permute to normalized values"),
                    _ => Value::Seq(v.into()),
                })
            }
            Value::Func(f) => {
                let mut out: Option<Vec<(Value, Value)>> = None;
                for (i, (k, v)) in f.keys.iter().zip(f.vals.iter()).enumerate() {
                    let (k2, v2) = (k.permute_opt(p), v.permute_opt(p));
                    if out.is_none() && (k2.is_some() || v2.is_some()) {
                        out = Some(f.keys[..i].iter().cloned().zip(f.vals[..i].iter().cloned()).collect());
                    }
                    if let Some(o) = out.as_mut() {
                        o.push((k2.unwrap_or_else(|| k.clone()), v2.unwrap_or_else(|| v.clone())));
                    }
                }
                Some(Value::func(out?).expect("normalized values permute to normalized values"))
            }
            Value::Lazy(_) => Some(self.permute(p)),
        }
    }

    // ---- hashing ----------------------------------------------------------

    /// A structural hash, compositional: a compound value's hash is a
    /// function of its children's hashes alone. (A per-allocation memo of
    /// these, and of permuted images, was measured and lost: 20.2s -> 22.4s
    /// on LeanScopedSyncHolds, 14.4s -> 15.5s on LeanChunkGC.)
    ///
    /// A function keeps its own, in its allocation (`Func::h`): a set of
    /// records that gains one, or a function of records with one changed,
    /// shares the others with the value it was made from, and hashing it
    /// reads their hashes instead of walking each record again (PaxosCommit,
    /// whose every step adds a message to a set of them: hashing was 26% of
    /// a worker's time). The hash is written once, by the worker that built
    /// or decoded the function: no other reads that allocation.
    pub fn hash(&self) -> u64 {
        match self {
            Value::Bool(b) => scalar(0x10 | *b as u64),
            Value::Int(n) => {
                let mut h = scalar(0x20);
                mix(&mut h, *n as u64);
                h
            }
            Value::Str(s) => scalar(0x30 | ((*s as u64) << 8)),
            Value::Model(s) => scalar(0x40 | ((*s as u64) << 8)),
            Value::Lazy(_) => self.materialize().expect("hashing an infinite set").hash(),
            _ => self.hash_node(),
        }
    }

    fn hash_node(&self) -> u64 {
        match self {
            Value::Set(xs) | Value::Seq(xs) => {
                let tag = if matches!(self, Value::Set(_)) { 0x50 } else { 0x60 };
                let mut h = scalar(tag | ((xs.len() as u64) << 8));
                xs.iter().for_each(|x| mix(&mut h, x.hash()));
                h
            }
            Value::Func(f) => {
                use std::sync::atomic::Ordering::Relaxed;
                let kept = f.h.load(Relaxed);
                if kept != 0 {
                    return kept;
                }
                let mut h = scalar(0x70 | ((f.keys.len() as u64) << 8));
                for (k, v) in f.keys.iter().zip(f.vals.iter()) {
                    mix(&mut h, k.hash());
                    mix(&mut h, v.hash());
                }
                // one that hashes to 0 is hashed again each time
                f.h.store(h, Relaxed);
                h
            }
            _ => self.hash(),
        }
    }
}

#[inline]
fn scalar(x: u64) -> u64 {
    let mut h = 0x243F_6A88_85A3_08D3_u64;
    mix(&mut h, x);
    h
}

/// One 64x64->128 multiply per word (wyhash's "mum"): cheap, and a far
/// better avalanche than FxHash's rotate-xor-multiply, which matters when
/// the 64-bit result is the only record that a state was seen.
#[inline(always)]
fn mix(h: &mut u64, x: u64) {
    let m = ((*h ^ x) as u128).wrapping_mul(0x9E37_79B9_7F4A_7C15_u128 | (0xA076_1D64_78BD_642F_u128 << 64));
    *h = (m as u64) ^ ((m >> 64) as u64);
}

/// A record's hash from its fields, without the record: `record_hash(n)`
/// for its n fields, then `record_hash_field` for each in the order of its
/// names. It is `Value::hash` of the record built from them (a VIEW part
/// that is a record is keyed so: see `Engine::view_part_hash`).
#[inline]
pub fn record_hash(n: usize) -> u64 {
    scalar(0x70 | ((n as u64) << 8))
}

#[inline]
pub fn record_hash_field(h: &mut u64, name: u32, v: &Value) -> R<()> {
    mix(h, Value::Str(name).hash());
    mix(h, if let Value::Lazy(_) = v { v.materialize()?.hash() } else { v.hash() });
    Ok(())
}

/// The hash of one variable's value.
#[inline]
pub fn var_hash(v: &Value) -> u64 {
    v.hash()
}

/// A state's fingerprint, from its per-variable hashes. Keeping the two
/// levels separate is what lets a successor reuse its parent's hash for
/// every variable the action left alone.
#[inline]
pub fn combine(hs: &[u64]) -> u64 {
    let mut h = 0x1319_8A2E_0370_7344_u64;
    for &x in hs {
        mix(&mut h, x);
    }
    // final avalanche (murmur3 fmix64)
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ (h >> 33)
}

pub fn fingerprint(vals: &[Value]) -> u64 {
    let hs: Vec<u64> = vals.iter().map(var_hash).collect();
    combine(&hs)
}

/// Cheap sufficient test for equality: the same scalar, or the same
/// allocation. A successor's untouched variables pass it.
#[inline]
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Str(x), Value::Str(y)) | (Value::Model(x), Value::Model(y)) => x == y,
        (Value::Set(x), Value::Set(y)) | (Value::Seq(x), Value::Seq(y)) => Arc::ptr_eq(x, y),
        (Value::Func(x), Value::Func(y)) => Arc::ptr_eq(x, y),
        _ => false,
    }
}

/// `v` for an UNCHANGED slot of the next state, without taking a reference
/// to it: a step leaves most variables unchanged. Built with unwinding, a
/// plain clone.
///
/// # Safety
///
/// The slot must be cleared with `unalias()` before `v` can be dropped, on
/// every path out, and nothing may drop or take the slot meanwhile.
#[inline(always)]
pub unsafe fn alias(v: &Value) -> Value {
    #[cfg(panic = "abort")]
    return unsafe { std::ptr::read(v) };
    #[cfg(not(panic = "abort"))]
    return v.clone();
}

/// Clears a slot `alias()` filled.
#[inline(always)]
pub fn unalias(slot: &mut Option<Value>) {
    #[cfg(panic = "abort")]
    std::mem::forget(slot.take());
    #[cfg(not(panic = "abort"))]
    {
        *slot = None;
    }
}

fn product(sets: &[Arc<[Value]>], cur: &mut Vec<Value>, f: &mut dyn FnMut(&[Value])) {
    if cur.len() == sets.len() {
        f(cur);
        return;
    }
    for x in sets[cur.len()].iter() {
        cur.push(x.clone());
        product(sets, cur, f);
        cur.pop();
    }
}

// ---- order and equality ----------------------------------------------------

impl Ord for Value {
    fn cmp(&self, o: &Value) -> Ordering {
        use Value::*;
        match (self, o) {
            (Bool(a), Bool(b)) => a.cmp(b),
            (Int(a), Int(b)) => a.cmp(b),
            (Str(a), Str(b)) | (Model(a), Model(b)) => a.cmp(b),
            (Set(a), Set(b)) | (Seq(a), Seq(b)) => {
                if Arc::ptr_eq(a, b) {
                    Ordering::Equal
                } else {
                    a.len().cmp(&b.len()).then_with(|| a[..].cmp(&b[..]))
                }
            }
            (Func(a), Func(b)) => {
                if Arc::ptr_eq(a, b) {
                    Ordering::Equal
                } else if Arc::ptr_eq(&a.keys, &b.keys) {
                    // one domain (records of one shape, functions over one
                    // set): the order below is the values' own
                    a.vals[..].cmp(&b.vals[..])
                } else {
                    // TLC: domain size, then (key, value) pairs interleaved.
                    a.keys.len().cmp(&b.keys.len()).then_with(|| {
                        for ((k1, v1), (k2, v2)) in a.keys.iter().zip(a.vals.iter()).zip(b.keys.iter().zip(b.vals.iter())) {
                            let c = k1.cmp(k2).then_with(|| v1.cmp(v2));
                            if c != Ordering::Equal {
                                return c;
                            }
                        }
                        Ordering::Equal
                    })
                }
            }
            (Lazy(_), _) | (_, Lazy(_)) => {
                let a = self.materialize().expect("comparing an infinite set");
                let b = o.materialize().expect("comparing an infinite set");
                a.cmp(&b)
            }
            _ => self.tag().cmp(&o.tag()),
        }
    }
}

impl PartialOrd for Value {
    fn partial_cmp(&self, o: &Value) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl PartialEq for Value {
    fn eq(&self, o: &Value) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}

impl Eq for Value {}

// ---- display ----------------------------------------------------------------

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fn list(f: &mut fmt::Formatter, open: &str, xs: &[Value], close: &str) -> fmt::Result {
            write!(f, "{open}")?;
            for (i, x) in xs.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{x}")?;
            }
            write!(f, "{close}")
        }
        match self {
            Value::Bool(b) => write!(f, "{}", if *b { "TRUE" } else { "FALSE" }),
            Value::Int(n) => write!(f, "{n}"),
            Value::Str(s) => write!(f, "{:?}", name(*s)),
            Value::Model(s) => write!(f, "{}", name(*s)),
            Value::Set(s) => list(f, "{", s, "}"),
            Value::Seq(s) => list(f, "<<", s, ">>"),
            Value::Func(fu) => {
                if fu.keys.iter().all(|k| matches!(k, Value::Str(_))) {
                    write!(f, "[")?;
                    for (i, (k, v)) in fu.keys.iter().zip(fu.vals.iter()).enumerate() {
                        let Value::Str(s) = k else { unreachable!() };
                        write!(f, "{}{} |-> {v}", if i > 0 { ", " } else { "" }, name(*s))?;
                    }
                    write!(f, "]")
                } else {
                    write!(f, "(")?;
                    for (i, (k, v)) in fu.keys.iter().zip(fu.vals.iter()).enumerate() {
                        write!(f, "{}{k} :> {v}", if i > 0 { " @@ " } else { "" })?;
                    }
                    write!(f, ")")
                }
            }
            Value::Lazy(l) => match &**l {
                Lazy::Nat => write!(f, "Nat"),
                Lazy::Int => write!(f, "Int"),
                Lazy::Strings => write!(f, "STRING"),
                Lazy::Subset(s) => write!(f, "SUBSET {s}"),
                Lazy::SeqOf(s) => write!(f, "Seq({s})"),
                Lazy::FuncSet(d, r) => write!(f, "[{d} -> {r}]"),
                Lazy::RecSet(_) => write!(f, "[record set]"),
                Lazy::Product(_) => write!(f, "[product set]"),
            },
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_agrees_with_ord() {
        let tup = |a: i64, b: i64| Value::Seq(vec![Value::Int(a), Value::Int(b)].into());
        let mut keys = vec![Value::Model(3), Value::Model(7), Value::Bool(false), Value::Bool(true), Value::Int(-5), Value::Int(1)];
        keys.extend([Value::Int(2), Value::Int(3), Value::Int(9), Value::Str(4), tup(1, 2), tup(1, 3)]);
        keys.sort();
        let probes = keys.iter().cloned().chain([Value::Model(5), Value::Int(0), Value::Int(4), Value::Int(10), Value::Str(1), tup(0, 0)]);
        for x in probes {
            // every length, so both the scan and the search are checked
            for n in 0..=keys.len() {
                assert_eq!(Value::find(&keys[..n], &x), keys[..n].binary_search(&x).ok(), "{x} in {n}");
            }
        }
        // longer runs, past the scan
        let mut long: Vec<Value> = (0..20).map(|i| Value::Model(i * 2)).chain((0..20).map(|i| Value::Int(i * 3))).collect();
        long.sort();
        for x in (0..42).map(Value::Model).chain((-1..62).map(Value::Int)) {
            for n in 0..=long.len() {
                assert_eq!(Value::find(&long[..n], &x), long[..n].binary_search(&x).ok(), "{x} in {n}");
            }
        }
        // consecutive runs, where the first try finds the key
        let mut runs: Vec<Value> = (5..17).map(Value::Model).chain((0..2).map(Value::Int)).chain((40..70).map(Value::Int)).collect();
        runs.sort();
        for x in (0..20).map(Value::Model).chain((-3..75).map(Value::Int)) {
            for lo in 0..runs.len() {
                for hi in lo..=runs.len() {
                    assert_eq!(Value::find(&runs[lo..hi], &x), runs[lo..hi].binary_search(&x).ok(), "{x} in {lo}..{hi}");
                }
            }
        }
    }

    /// Every reference-counted node of `a`, in visiting order, as addresses.
    fn nodes(v: &Value, out: &mut Vec<usize>) {
        match v {
            Value::Bool(_) | Value::Int(_) | Value::Str(_) | Value::Model(_) => {}
            Value::Set(xs) | Value::Seq(xs) => {
                out.push(xs.as_ptr() as usize);
                xs.iter().for_each(|x| nodes(x, out));
            }
            Value::Func(f) => {
                out.push(Arc::as_ptr(f) as usize);
                out.push(f.keys.as_ptr() as usize);
                f.keys.iter().chain(f.vals.iter()).for_each(|x| nodes(x, out));
            }
            Value::Lazy(l) => {
                out.push(Arc::as_ptr(l) as usize);
                match &**l {
                    Lazy::Subset(a) | Lazy::SeqOf(a) => nodes(a, out),
                    Lazy::FuncSet(a, b) => {
                        nodes(a, out);
                        nodes(b, out)
                    }
                    Lazy::Product(xs) => xs.iter().for_each(|x| nodes(x, out)),
                    Lazy::RecSet(fs) => fs.iter().for_each(|(_, x)| nodes(x, out)),
                    Lazy::Nat | Lazy::Int | Lazy::Strings => {}
                }
            }
        }
    }

    #[test]
    fn deep_clone_is_equal_and_shares_no_counted_node() {
        let leaf = Value::Set(vec![Value::Int(1), Value::Str(3)].into());
        let f = Value::Func(Arc::new(Func::new(
            vec![Value::Model(0), Value::Model(1)].into(),
            vec![leaf.clone(), Value::Seq(vec![leaf.clone(), Value::Bool(true)].into())].into(),
        )));
        let lazy = Value::Lazy(Arc::new(Lazy::FuncSet(leaf.clone(), Value::Lazy(Arc::new(Lazy::SeqOf(leaf.clone()))))));
        let rec = Value::Lazy(Arc::new(Lazy::RecSet(vec![(7, leaf.clone())].into())));
        let v = Value::Seq(vec![f, lazy, rec, Value::Lazy(Arc::new(Lazy::Nat))].into());

        let c = v.deep_clone();
        // Printed, not ==: Seq(S) is infinite and cannot be compared.
        assert_eq!(format!("{c:?}"), format!("{v:?}"), "the copy must be the same value");
        let (mut a, mut b) = (Vec::new(), Vec::new());
        nodes(&v, &mut a);
        nodes(&c, &mut b);
        assert_eq!(a.len(), b.len(), "same shape");
        assert!(a.len() > 10, "the fixture must reach every kind of node");
        let shared: Vec<_> = b.iter().filter(|p| a.contains(p)).collect();
        assert!(shared.is_empty(), "the copy shares {} counted nodes with the original", shared.len());
    }

    #[test]
    fn update_changes_an_unshared_value_in_place_and_copies_a_shared_one() {
        let ints = |xs: &[i64]| -> Vec<Value> { xs.iter().map(|&x| Value::Int(x)).collect() };
        let func = Value::Func(Arc::new(Func::new(ints(&[1, 2]).into(), ints(&[10, 20]).into())));
        let seq = Value::Seq(ints(&[10, 20]).into());
        let node = |v: &Value| match v {
            Value::Func(f) => Arc::as_ptr(f) as *const u8,
            Value::Seq(s) => s.as_ptr() as *const u8,
            _ => unreachable!(),
        };
        let at = |v: &Value, k: i64| v.apply(&Value::Int(k)).unwrap();
        let bump = |old: Value| -> R<Value> { Ok(Value::Int(old.as_int()? + 1)) };
        for f in [func, seq] {
            // nothing else holds f: its own node changes, g given the old entry
            let was = node(&f);
            let f = f.update(&Value::Int(2), bump).unwrap();
            assert_eq!(node(&f), was, "{f}: an unshared value must change in place");
            assert_eq!(at(&f, 2), Value::Int(21));
            // another holder: a copy changes, and the holder still sees the old entry
            let held = f.clone();
            let g = f.update(&Value::Int(1), bump).unwrap();
            assert_ne!(node(&g), node(&held), "{g}: a shared value must be copied");
            assert_eq!((at(&held, 1), at(&g, 1)), (Value::Int(10), Value::Int(11)));
            // a key outside the domain: no change, and g is not called
            let was = node(&g);
            let g = g.update(&Value::Int(3), |_| panic!("no entry at 3")).unwrap();
            assert_eq!((node(&g), at(&g, 1), at(&g, 2)), (was, Value::Int(11), Value::Int(21)));
        }
    }

    #[test]
    fn a_field_is_found_where_it_was_last_or_by_search() {
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        let rec = |ids: &[u32]| Value::Func(Arc::new(Func::new(ids.iter().map(|i| Value::Str(*i)).collect(), ids.iter().map(|i| Value::Int(*i as i64 * 10)).collect())));
        // two shapes wide enough to be hinted, field 29 at another place in each
        let wide = rec(&[3, 5, 9, 11, 13, 17, 19, 23, 29, 31]);
        let other = rec(&[5, 9, 11, 13, 17, 19, 23, 29, 31, 37]);
        assert!(wide.pairs().unwrap().len() > HINTED);
        // from every place a hint can have, also one past the end
        for start in 0..12 {
            let hints = [AtomicU32::new(start)];
            let hint = &hints[0];
            assert_eq!(wide.field_hinted(29, &hints, 0).unwrap(), &Value::Int(290));
            assert_eq!(hint.load(Relaxed), 8, "where it was found is tried next");
            // a record of another shape has it elsewhere: found, and the place kept
            assert_eq!(other.field_hinted(29, &hints, 0).unwrap(), &Value::Int(290));
            assert_eq!(hint.load(Relaxed), 7);
            assert_eq!(wide.field_hinted(29, &hints, 0).unwrap(), &Value::Int(290));
            assert!(other.field_hinted(3, &hints, 0).is_err(), "no such field");
            assert!(Value::Int(1).field_hinted(3, &hints, 0).is_err(), "not a record");
            // a small record is searched, and leaves the hint alone
            let (small, was) = (rec(&[3, 29]), hint.load(Relaxed));
            assert_eq!(small.field_hinted(29, &hints, 0).unwrap(), &Value::Int(290));
            assert_eq!(hint.load(Relaxed), was);
            assert!(small.field_hinted(5, &hints, 0).is_err());
        }
    }

    #[test]
    fn a_records_hash_from_its_fields_is_the_records() {
        let inner = Value::Set(vec![Value::Int(1), Value::Int(2)].into());
        let lazy = Value::Lazy(Arc::new(Lazy::Subset(inner.clone())));
        let fields = [(4u32, Value::Int(7)), (6, inner.clone()), (8, Value::Str(2)), (11, lazy.clone())];
        let rec = Value::func_sorted(fields.iter().map(|(k, v)| (Value::Str(*k), v.clone().normalized().unwrap())).collect());
        let mut h = record_hash(fields.len());
        for (k, v) in &fields {
            record_hash_field(&mut h, *k, v).unwrap();
        }
        assert_eq!(h, rec.hash());
        let mut h = record_hash(1);
        assert!(record_hash_field(&mut h, 4, &Value::Lazy(Arc::new(Lazy::Nat))).is_err(), "an infinite set is an error, as in the record");
    }

    #[test]
    fn a_function_over_a_set_is_the_one_built_from_pairs() {
        let set = |xs: Vec<Value>| match Value::set(xs).unwrap() {
            Value::Set(s) => s,
            _ => unreachable!(),
        };
        let doms = [
            vec![],
            vec![Value::Int(1)],
            vec![Value::Int(1), Value::Int(2), Value::Int(3)],
            // not 1..n: from 0, from 2, with a gap, with another kind before or after
            vec![Value::Int(0), Value::Int(1)],
            vec![Value::Int(2), Value::Int(3)],
            vec![Value::Int(1), Value::Int(3)],
            vec![Value::Model(0), Value::Int(1), Value::Int(2)],
            vec![Value::Int(1), Value::Int(2), Value::Str(5)],
            vec![Value::Model(3), Value::Model(4)],
            vec![Value::Str(7), Value::Str(9)],
        ];
        for d in doms {
            let keys = set(d);
            let vals: Vec<Value> = (0..keys.len() as i64).map(|i| Value::Int(10 * i)).collect();
            let pairs: Vec<(Value, Value)> = keys.iter().cloned().zip(vals.iter().cloned()).collect();
            let (over, from_pairs) = (Value::func_over(keys.clone(), vals), Value::func(pairs).unwrap());
            assert_eq!(over, from_pairs);
            assert_eq!(matches!(over, Value::Seq(_)), matches!(from_pairs, Value::Seq(_)), "{over}: a sequence or not, as from pairs");
            assert_eq!(over.hash(), from_pairs.hash());
            if let Value::Func(f) = &over {
                assert!(Arc::ptr_eq(&f.keys, &keys), "{over}: the set's elements are the keys");
            }
        }
    }

    #[test]
    fn a_function_changed_in_place_is_hashed_again() {
        // a function of two records
        let make = |a: i64, b: i64| {
            let rec = |x: i64| Value::Func(Arc::new(Func::new(vec![Value::Str(1), Value::Str(2)].into(), vec![Value::Int(x), Value::Int(7)].into())));
            Value::Func(Arc::new(Func::new(vec![Value::Model(0), Value::Model(1)].into(), vec![rec(a), rec(b)].into())))
        };
        let node = |v: &Value| match v {
            Value::Func(f) => Arc::as_ptr(f),
            _ => unreachable!(),
        };
        let f = make(1, 2);
        // the function and both records now keep their hashes
        let before = f.hash();
        assert_eq!(before, make(1, 2).hash());
        // one record's field changes where it is, and so the function's entry
        let (was, was_rec) = (node(&f), node(f.apply_ref(&Value::Model(1)).unwrap()));
        let f = f.update(&Value::Model(1), |rec| rec.update(&Value::Str(1), |_| Ok(Value::Int(3)))).unwrap();
        assert_eq!((node(&f), node(f.apply_ref(&Value::Model(1)).unwrap())), (was, was_rec), "{f}: unshared, both change in place");
        assert_eq!(f, make(1, 3));
        assert_eq!(f.hash(), make(1, 3).hash(), "{f}: a hash kept from before the change");
        assert_ne!(f.hash(), before);
    }
}
