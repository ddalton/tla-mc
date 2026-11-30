//! A LET RECURSIVE operator runs in a frame of its own (`Compiler::lift`),
//! and sees what its LET sees: LET operators, the operator arguments of the
//! operator it is defined in, other LET RECURSIVE operators, and the locals
//! any of them read. CommunityModules' folds (`MapThenFoldSet` and those
//! built on it) depend on this. Each engine checks a spec whose invariant
//! gives every result in closed form.
//!
//! Builds a generated crate (debug), so it takes a minute the first time.

use std::path::{Path, PathBuf};
use std::process::Command;

const SPEC: &str = r#"---- MODULE LetRecScope ----
EXTENDS Integers
VARIABLES n, t

\* CommunityModules' MapThenFoldSet (Folds) and folds built on it
\* (FiniteSetsExt, SequencesExt): a recursive LET function calling the
\* operator arguments of the operator it is defined in
MapThenFoldSet(op(_,_), base, f(_), choose(_), S) ==
  LET iter[s \in SUBSET S] ==
        IF s = {} THEN base
        ELSE LET x == choose(s)
             IN  op(f(x), iter[s \ {x}])
  IN  iter[S]
FoldSet(op(_,_), base, set) ==
  MapThenFoldSet(op, base, LAMBDA x : x, LAMBDA s : CHOOSE x \in s : TRUE, set)
Max(S) == CHOOSE x \in S : \A y \in S : x >= y
Min(S) == CHOOSE x \in S : \A y \in S : x =< y
FoldLeft(op(_, _), base, seq) ==
  MapThenFoldSet(LAMBDA x,y : op(y,x), base, LAMBDA i : seq[i], LAMBDA S : Max(S), DOMAIN seq)
FoldRight(op(_, _), seq, base) ==
  MapThenFoldSet(op, base, LAMBDA i : seq[i], LAMBDA S : Min(S), DOMAIN seq)

\* a LET RECURSIVE calling a LET operator that reads a parameter and a LET value
SumW(S, k) == LET c == k * 10
                  W(a, y) == a + y * k + c
                  RECURSIVE G(_, _)
                  G(a, T) == IF T = {} THEN a
                             ELSE LET w == CHOOSE z \in T : TRUE IN G(W(a, w), T \ {w})
              IN G(0, S)

\* a LET RECURSIVE calling another; both read m
Sib(m) == LET RECURSIVE A(_)
              A(j) == IF j = 0 THEN 0 ELSE m + A(j - 1)
              RECURSIVE B(_)
              B(j) == IF j = 0 THEN A(3) + m ELSE 1 + B(j - 1)
          IN B(2)

\* a LET RECURSIVE applying a recursive function defined in the same LET
Tri(m) == LET g[i \in 0..m] == IF i = 0 THEN 0 ELSE g[i - 1] + i
              RECURSIVE H(_)
              H(j) == IF j = 0 THEN 0 ELSE g[j] + H(j - 1)
          IN H(m)

Init == n = 0 /\ t = 0
Next == n < 4 /\ n' = n + 1 /\ t' = SumW(0..n, 2)

Inv == /\ t = (n - 1) * n + 20 * n
       /\ SumW(0..n, 3) = 3 * ((n * (n + 1)) \div 2) + (n + 1) * 30
       /\ FoldSet(LAMBDA a, b : a + b, 0, 0..n) = (n * (n + 1)) \div 2
       \* the LAMBDA reads k, bound where FoldSet is called
       /\ \A k \in {2, 5} : FoldSet(LAMBDA a, b : a * k + b, 0, 0..n) = k * ((n * (n + 1)) \div 2)
       \* order matters; FoldLeft's LAMBDA calls op, the name of the
       \* parameter it is bound to
       /\ FoldLeft(LAMBDA a, b : a - b, 0, <<n, 1>>) = -n - 1
       /\ FoldRight(LAMBDA a, b : a - b, <<n, 1>>, 0) = n - 1
       /\ Sib(n) = 2 + 4 * n
       /\ Tri(n) = (n * (n + 1) * (n + 2)) \div 6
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
        .args(["-codegen", crate_dir.to_str().unwrap(), "-config", "LetRecScope.cfg", "LetRecScope.tla"]));
    assert!(crate_dir.join("src/main.rs").exists(), "codegen failed: {out}");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codegen-letrec-scope");
    let out = run(Command::new(env!("CARGO"))
        .current_dir(&crate_dir)
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "--offline", "--quiet"]));
    let bin = target.join("debug/tlcgen-letrecscope");
    assert!(bin.exists(), "the generated crate must build: {out}");
    bin
}

#[test]
fn let_recursive_sees_its_enclosing_operators() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("letrec-scope");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("LetRecScope.tla"), SPEC).unwrap();
    std::fs::write(dir.join("LetRecScope.cfg"), CFG).unwrap();
    let tla_mc = PathBuf::from(env!("CARGO_BIN_EXE_tla-mc"));
    let bin = generated(&dir);
    for (who, exe, engine) in [("interp", &tla_mc, Some("interp")), ("closure", &tla_mc, Some("closure")), ("generated", &bin, None)] {
        let mut cmd = Command::new(exe);
        cmd.current_dir(&dir);
        if let Some(e) = engine {
            cmd.args(["-engine", e]);
        }
        let out = run(cmd.args(["-workers", "2", "-metadir", dir.join(format!("md-{who}")).to_str().unwrap(), "-config", "LetRecScope.cfg", "LetRecScope.tla"]));
        assert!(out.contains("No error has been found"), "{who}: {out}");
        assert!(out.contains(" 5 distinct states found"), "{who}: {out}");
    }
}
