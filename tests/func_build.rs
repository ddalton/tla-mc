//! Functions built without copying their domain: `[x \in S |-> ...]` over a
//! set takes the set's elements as its keys (`Value::func_over`), a record
//! constructor takes its field names from the constant pool, a set of
//! records or of functions is enumerated over one array of keys, and a
//! record, tuple or set written out from constants is a pool constant, in
//! generated checkers. Each must be the value built from pairs: a sequence
//! over 1..n and over no element, a function otherwise, equal to and ordered
//! with the same value built another way. The invariant gives every variable
//! in closed form; TLC 1.8.0 checks the spec to the same 4 states.
//!
//! Builds a generated crate (debug), so it takes a minute the first time.

use std::path::{Path, PathBuf};
use std::process::Command;

const SPEC: &str = r#"---- MODULE FuncBuild ----
EXTENDS Naturals, FiniteSets, Sequences
CONSTANT P
VARIABLES n, f, g, h, e, r, m, t
D == {2, 3, 5}
Init == /\ n = 0
        /\ f = [p \in P |-> 0]
        /\ g = [i \in 1..3 |-> 0]
        /\ h = [i \in D |-> 0]
        /\ e = [i \in {} |-> 0]
        /\ r = [a |-> 0, b |-> <<>>]
        /\ m = {}
        /\ t = <<0, {}, [k |-> "v"]>>
Next == /\ n < 3
        /\ n' = n + 1
        \* over model values, over 1..3 (a sequence), over integers that are not 1..n
        /\ f' = [p \in P |-> f[p] + 1]
        /\ g' = [i \in DOMAIN g |-> g[i] + i]
        /\ h' = [i \in D |-> h[i] + i * n]
        \* over no element: the empty sequence
        /\ e' = [i \in {x \in D : x > 5} |-> i]
        \* a record of values; a set of one made here and one written out
        /\ r' = [a |-> r.a + 1, b |-> Append(r.b, n)]
        /\ m' = m \cup {[type |-> "req", id |-> n], [type |-> "done"]}
        /\ t' = <<n', {[type |-> "done"]}, [k |-> "v"]>>
Recs == [x : 0..n, y : {"a", "b"}]
Funs == [D -> 0..n]
Seqs == [1..2 -> 0..n]
Inv == /\ DOMAIN f = P /\ \A p \in P : f[p] = n
       /\ g = <<n, 2 * n, 3 * n>> /\ Len(g) = 3
       /\ DOMAIN h = D /\ \A i \in D : h[i] = i * ((n * (n - 1)) \div 2)
       /\ e = <<>> /\ DOMAIN e = {}
       /\ r.a = n /\ Len(r.b) = n /\ DOMAIN r = {"a", "b"}
       /\ Cardinality(m) = (IF n = 0 THEN 0 ELSE n + 1)
       /\ ([type |-> "done"] \in m) = (n > 0)
       /\ \A i \in 0..(n - 1) : [type |-> "req", id |-> i] \in m
       /\ t = <<n, IF n = 0 THEN {} ELSE {[type |-> "done"]}, [k |-> "v"]>> /\ t[3].k = "v"
       \* a set of records and two of functions, enumerated
       /\ \A q \in Recs : q.x <= n /\ q \in Recs
       /\ {q \in Recs : q.x = n} = {[x |-> n, y |-> "a"], [x |-> n, y |-> "b"]}
       /\ \A q \in Funs : DOMAIN q = D
       /\ {q \in Funs : q[2] = n /\ q[3] = n /\ q[5] = n} = {[i \in D |-> n]}
       /\ \A q \in Seqs : Len(q) = 2
       /\ {q \in Seqs : q[1] = n /\ q[2] = 0} = {<<n, 0>>}
====
"#;

const CFG: &str = "CONSTANT P = {p1, p2, p3}\nINIT Init\nNEXT Next\nCHECK_DEADLOCK FALSE\nINVARIANT Inv\n";

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().expect("spawn");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

fn generated(dir: &Path) -> PathBuf {
    let crate_dir = dir.join("gen");
    let out = run(Command::new(env!("CARGO_BIN_EXE_tla-mc"))
        .current_dir(dir)
        .args(["-codegen", crate_dir.to_str().unwrap(), "-config", "FuncBuild.cfg", "FuncBuild.tla"]));
    let main = std::fs::read_to_string(crate_dir.join("src/main.rs")).unwrap_or_else(|_| panic!("codegen failed: {out}"));
    assert!(main.contains("Value::func_over("), "a function over one set must take the set's elements as its keys");
    assert!(!main.contains("Value::func_sorted("), "a record's field names, and a record of constants, must come from the pool");
    assert!(!main.contains("Value::set(vec![])"), "an empty set written out must come from the pool");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codegen-func-build");
    let out = run(Command::new(env!("CARGO"))
        .current_dir(&crate_dir)
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "--offline", "--quiet"]));
    let bin = target.join("debug/tlcgen-funcbuild");
    assert!(bin.exists(), "the generated crate must build: {out}");
    bin
}

#[test]
fn a_function_built_over_a_set_is_the_one_built_from_pairs() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("func-build");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("FuncBuild.tla"), SPEC).unwrap();
    std::fs::write(dir.join("FuncBuild.cfg"), CFG).unwrap();
    let tla_mc = PathBuf::from(env!("CARGO_BIN_EXE_tla-mc"));
    let bin = generated(&dir);
    for (who, exe, engine) in [("interp", &tla_mc, Some("interp")), ("closure", &tla_mc, Some("closure")), ("generated", &bin, None)] {
        let mut cmd = Command::new(exe);
        cmd.current_dir(&dir);
        if let Some(e) = engine {
            cmd.args(["-engine", e]);
        }
        let out = run(cmd.args(["-workers", "2", "-metadir", dir.join(format!("md-{who}")).to_str().unwrap(), "-config", "FuncBuild.cfg", "FuncBuild.tla"]));
        assert!(out.contains("No error has been found"), "{who}: {out}");
        assert!(out.contains(" 4 distinct states found"), "{who}: {out}");
    }
}
