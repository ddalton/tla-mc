//! A LET operator, or a zero-arity LET definition, whose body is an
//! action is expanded where it is used as an action, as TLC does, so its
//! primes assign; a zero-arity one read as a value is still evaluated once.
//! Quint's TLA+ output puts the arms of every `match` in LET operators
//! (`LET __QUINT_LAMBDA3(v) == x' := v IN __QUINT_LAMBDA3(...)`). Each
//! engine checks a spec whose invariant gives every variable in closed
//! form, in Init and Next.
//!
//! Builds a generated crate (debug), so it takes a minute the first time.

use std::path::{Path, PathBuf};
use std::process::Command;

const SPEC: &str = r#"---- MODULE LetAction ----
EXTENDS Integers
VARIABLES x, y, k

__x := __e == __x = __e
\* an operator taking an operator
Do(A(_), v) == A(v)

Init == LET Start(a) == x = a /\ y = a
            Zero == k = 0
        IN Start(0) /\ Zero

Next == /\ x < 4
        /\ LET Inc(a) == x' := a + 1
               Keep == UNCHANGED y
               Twice == y' = 2 * x'
               \* read as a value below, after x' is assigned
               Up == x' > x
           IN /\ CASE x % 2 = 0 -> Inc(x) /\ Keep
                   [] OTHER -> \E d \in {1} : Do(Inc, x + d - 1) /\ Twice
              /\ k' = IF Up THEN k + 1 ELSE k

Inv == k = x /\ y = 2 * (x - (x % 2))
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
        .args(["-codegen", crate_dir.to_str().unwrap(), "-config", "LetAction.cfg", "LetAction.tla"]));
    assert!(crate_dir.join("src/main.rs").exists(), "codegen failed: {out}");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codegen-let-action");
    let bin = target.join("debug/tlcgen-letaction");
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
fn let_definitions_used_as_actions_assign() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("let-action");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("LetAction.tla"), SPEC).unwrap();
    std::fs::write(dir.join("LetAction.cfg"), CFG).unwrap();
    let tla_mc = PathBuf::from(env!("CARGO_BIN_EXE_tla-mc"));
    let bin = generated(&dir);
    for (who, exe, engine) in [("interp", &tla_mc, Some("interp")), ("closure", &tla_mc, Some("closure")), ("generated", &bin, None)] {
        let mut cmd = Command::new(exe);
        cmd.current_dir(&dir);
        if let Some(e) = engine {
            cmd.args(["-engine", e]);
        }
        let out = run(cmd.args(["-workers", "2", "-metadir", dir.join(format!("md-{who}")).to_str().unwrap(), "-config", "LetAction.cfg", "LetAction.tla"]));
        assert!(out.contains("No error has been found"), "{who}: {out}");
        assert!(out.contains(" 5 distinct states found"), "{who}: {out}");
    }
}
