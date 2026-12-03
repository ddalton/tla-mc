//! A zero-arity operator that reaches no state variable is evaluated once,
//! at load. With operators that call each other, one of which reads a
//! variable, the others used to be taken for constants: the walk assumed
//! an operator it was still in was constant, and kept that answer. A
//! zero-arity caller was then evaluated at load with no state, and the
//! load crashed with an index out of bounds (#12). A cycle that reaches no
//! variable is still a constant. Each engine checks a spec whose invariant
//! gives both in closed form.
//!
//! Builds a generated crate (debug), so it takes a minute the first time.

use std::path::{Path, PathBuf};
use std::process::Command;

const SPEC: &str = r#"---- MODULE MutRec ----
EXTENDS Integers
VARIABLE x

\* A reads x; B reaches it only through A, and Z only through B
RECURSIVE A(_), B(_)
A(n) == IF n = 0 THEN x ELSE B(n - 1)
B(n) == A(n)
Z == B(3)

\* a cycle that reaches no variable: K is a constant
RECURSIVE P(_), Q(_)
P(n) == IF n = 0 THEN 1 ELSE Q(n - 1) + 1
Q(n) == P(n)
K == Q(3)

Init == x = 0
\* A is used first, so the walk starts there: from Z, it found that A
\* reads x before it came back to B
Next == x < 3 /\ x' = A(1) + 1
Inv == Z = x /\ K = 4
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
        .args(["-codegen", crate_dir.to_str().unwrap(), "-config", "MutRec.cfg", "MutRec.tla"]));
    assert!(crate_dir.join("src/main.rs").exists(), "codegen failed: {out}");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codegen-mutual-recursion");
    let bin = target.join("debug/tlcgen-mutrec");
    // an old binary must not stand in for one that failed to build
    let _ = std::fs::remove_file(&bin);
    let out = run(Command::new(env!("CARGO"))
        .current_dir(&crate_dir)
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "--offline", "--quiet"]));
    assert!(bin.exists(), "the generated crate must build: {out}");
    bin
}

#[test]
fn operators_calling_each_other_are_constant_only_when_none_reads_the_state() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mutual-recursion-load");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("MutRec.tla"), SPEC).unwrap();
    std::fs::write(dir.join("MutRec.cfg"), CFG).unwrap();
    let tla_mc = PathBuf::from(env!("CARGO_BIN_EXE_tla-mc"));
    let bin = generated(&dir);
    for (who, exe, engine) in [("interp", &tla_mc, Some("interp")), ("closure", &tla_mc, Some("closure")), ("generated", &bin, None)] {
        let mut cmd = Command::new(exe);
        cmd.current_dir(&dir);
        if let Some(e) = engine {
            cmd.args(["-engine", e]);
        }
        let out = run(cmd.args(["-workers", "2", "-metadir", dir.join(format!("md-{who}")).to_str().unwrap(), "-config", "MutRec.cfg", "MutRec.tla"]));
        assert!(out.contains("No error has been found"), "{who}: {out}");
        assert!(out.contains(" 4 distinct states found"), "{who}: {out}");
    }
}
