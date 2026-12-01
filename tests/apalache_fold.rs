//! Apalache's folds, `ApaFoldSet`, `ApaFoldSeqLeft` and `Repeat`, which
//! Quint's TLA+ output uses for every `fold`: Apalache.tla defines them as
//! RECURSIVE operators taking an operator argument, which tla-mc inlines,
//! so they run as a loop (`Expr::Fold`) instead. A set is folded in the
//! order Apalache's own definition takes its elements (`RefFold` below).
//! Each engine checks a spec whose invariant gives every result in closed
//! form or as that definition computes it.
//!
//! Builds a generated crate (debug), so it takes a minute the first time.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The definitions the spec uses, as Apalache.tla gives them.
const APALACHE: &str = r#"---- MODULE Apalache ----
EXTENDS Integers, Sequences
__x := __e == __x = __e
RECURSIVE ApaFoldSet(_, _, _)
ApaFoldSet(__Op(_,_), __v, __S) ==
    IF __S = {}
    THEN __v
    ELSE LET __w == CHOOSE __x \in __S: TRUE IN
         LET __T == __S \ {__w} IN
         ApaFoldSet(__Op, __Op(__v,__w), __T)
RECURSIVE ApaFoldSeqLeft(_, _, _)
ApaFoldSeqLeft(__Op(_,_), __v, __seq) ==
    IF __seq = <<>>
    THEN __v
    ELSE ApaFoldSeqLeft(__Op, __Op(__v, Head(__seq)), Tail(__seq))
RECURSIVE Repeat(_,_,_)
Repeat(__F(_,_), __N, __x) ==
    IF __N <= 0
    THEN __x
    ELSE __F(Repeat(__F, __N - 1, __x), __N)
====
"#;

const SPEC: &str = r#"---- MODULE FoldToy ----
EXTENDS Integers, Sequences, Apalache
VARIABLES n, s
A == INSTANCE Apalache

\* ApaFoldSet's definition, written out: the order a set is folded in
RECURSIVE RefFold(_, _)
RefFold(v, S) == IF S = {} THEN v
                 ELSE LET w == CHOOSE x \in S : TRUE IN RefFold(Append(v, w), S \ {w})

Plus(a, b) == a + b
Words == {"pear", "fig", "apple", "kiwi"}
Recs == {[k |-> i, w |-> 5 - i] : i \in 1..3} \cup {[k |-> n, w |-> 0]}

\* as Quint writes a fold: the operator a LET-defined lambda
Sum(S) == LET __QUINT_LAMBDA1(acc, x) == acc + x IN ApaFoldSet(__QUINT_LAMBDA1, 0, S)

Init == /\ n := 0
        \* reads n, which Init assigns
        /\ s := ApaFoldSet(Plus, 0, {n})
        \* a guard on the assigned variables
        /\ ApaFoldSet(LAMBDA a, x : a /\ x = 0, TRUE, {n, s})
Next == /\ n < 4
        /\ n' := n + 1
        /\ s' := Sum(0..n')

Inv == /\ s = (n * (n + 1)) \div 2
       /\ Sum(0..n) = s
       /\ ApaFoldSet(+, 0, 0..n) = s
       /\ ApaFoldSet(Plus, 0, 0..n) = s
       /\ ApaFoldSet(LAMBDA a, x : Append(a, x), <<>>, Words) = RefFold(<<>>, Words)
       /\ ApaFoldSet(LAMBDA a, x : Append(a, x), <<>>, Recs) = RefFold(<<>>, Recs)
       /\ ApaFoldSet(LAMBDA a, x : a * 10 + x, 0, {3, 1, 2}) = 123
       /\ ApaFoldSeqLeft(LAMBDA a, x : a * 10 + x, 0, <<3, 1, n>>) = 310 + n
       /\ ApaFoldSeqLeft(LAMBDA a, x : a - x, 0, <<>>) = 0
       \* the sequence an inlined LET operator's (a block in generated code)
       /\ LET Tw(m) == <<m, m + 1>> IN ApaFoldSeqLeft(Plus, 0, Tw(n)) = 2 * n + 1
       /\ Repeat(LAMBDA a, i : a * 2 + i, n, 1) = 3 * 2^n - n - 2
       /\ A!Repeat(LAMBDA a, i : a + i, n, 0) = s
       \* the operator reads k, bound where the fold is; a fold in a fold
       /\ \A k \in {2, 3} : ApaFoldSet(LAMBDA a, x : a + k * x, 0, 0..n) = k * s
       /\ ApaFoldSet(LAMBDA a, T : a + ApaFoldSet(Plus, 0, T), 0, {0..n, {10}}) = s + 10
====
"#;

const CFG: &str = "INIT Init\nNEXT Next\nCHECK_DEADLOCK FALSE\nINVARIANT Inv\n";

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().expect("spawn");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

fn generated(dir: &Path) -> PathBuf {
    let crate_dir = dir.join("gen");
    let out = run(Command::new(env!("CARGO_BIN_EXE_tla-mc"))
        .current_dir(dir)
        .args(["-codegen", crate_dir.to_str().unwrap(), "-config", "FoldToy.cfg", "FoldToy.tla"]));
    let main = std::fs::read_to_string(crate_dir.join("src/main.rs")).unwrap_or_else(|_| panic!("codegen failed: {out}"));
    assert!(main.contains("let mut a"), "the folds must be compiled, not left to the interpreter");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codegen-apalache-fold");
    let bin = target.join("debug/tlcgen-foldtoy");
    // a failed build must not leave the last run's binary to be found
    let _ = std::fs::remove_file(&bin);
    let out = run(Command::new(env!("CARGO"))
        .current_dir(&crate_dir)
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "--offline", "--quiet"]));
    assert!(bin.exists(), "the generated crate must build: {out}");
    bin
}

#[test]
fn apalache_folds_run_as_loops_in_the_definitions_order() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("apalache-fold");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Apalache.tla"), APALACHE).unwrap();
    std::fs::write(dir.join("FoldToy.tla"), SPEC).unwrap();
    std::fs::write(dir.join("FoldToy.cfg"), CFG).unwrap();
    let tla_mc = PathBuf::from(env!("CARGO_BIN_EXE_tla-mc"));
    let bin = generated(&dir);
    for (who, exe, engine) in [("interp", &tla_mc, Some("interp")), ("closure", &tla_mc, Some("closure")), ("generated", &bin, None)] {
        let mut cmd = Command::new(exe);
        cmd.current_dir(&dir);
        if let Some(e) = engine {
            cmd.args(["-engine", e]);
        }
        let out = run(cmd.args(["-workers", "2", "-metadir", dir.join(format!("md-{who}")).to_str().unwrap(), "-config", "FoldToy.cfg", "FoldToy.tla"]));
        assert!(out.contains("No error has been found"), "{who}: {out}");
        assert!(out.contains(" 5 distinct states found"), "{who}: {out}");
    }
}

/// An operator of the same name that is not Apalache's keeps its meaning.
#[test]
fn a_fold_not_from_apalache_is_its_own_definition() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("apalache-fold-own");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let spec = "---- MODULE OwnFold ----\nEXTENDS Integers\nVARIABLE x\n\
                ApaFoldSet(op(_, _), v, S) == 42\n\
                Init == x = 0\nNext == x < 1 /\\ x' = x + 1\n\
                Inv == ApaFoldSet(LAMBDA a, b : a + b, 0, {1, 2}) = 42\n====\n";
    std::fs::write(dir.join("OwnFold.tla"), spec).unwrap();
    std::fs::write(dir.join("OwnFold.cfg"), CFG).unwrap();
    let out = run(Command::new(env!("CARGO_BIN_EXE_tla-mc")).current_dir(&dir).args(["-metadir", dir.join("md").to_str().unwrap(), "OwnFold.tla"]));
    assert!(out.contains("No error has been found"), "{out}");
}
