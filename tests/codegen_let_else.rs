//! The generated code matches a sequence with `let Value::Seq(q) = (e)
//! else { ... }` (SelectSeq, ApaFoldSeqLeft). Rust refuses a let-else
//! whose expression ends in `}`, and a sequence a LET or an inlined LET
//! operator computes is a block, so e goes in parentheses; without them the
//! generated crate did not build. Each engine checks a spec whose invariant
//! gives the results in closed form.
//!
//! Builds a generated crate (debug), so it takes a minute the first time.

use std::path::{Path, PathBuf};
use std::process::Command;

const SPEC: &str = r#"---- MODULE SelSeqBlock ----
EXTENDS Integers, Sequences
VARIABLE n

Init == n = 0
Next == n < 3 /\ n' = n + 1

Inv == /\ SelectSeq(LET q == <<n, n + 1, n + 2>> IN q, LAMBDA e : e > n) = <<n + 1, n + 2>>
       /\ LET Tw(m) == <<m, 0, m>> IN Len(SelectSeq(Tw(n), LAMBDA e : e = 0)) = IF n = 0 THEN 3 ELSE 1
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
        .args(["-codegen", crate_dir.to_str().unwrap(), "-config", "SelSeqBlock.cfg", "SelSeqBlock.tla"]));
    assert!(crate_dir.join("src/main.rs").exists(), "codegen failed: {out}");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codegen-let-else");
    let bin = target.join("debug/tlcgen-selseqblock");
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
fn select_seq_of_a_block_builds() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("let-else");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SelSeqBlock.tla"), SPEC).unwrap();
    std::fs::write(dir.join("SelSeqBlock.cfg"), CFG).unwrap();
    let tla_mc = PathBuf::from(env!("CARGO_BIN_EXE_tla-mc"));
    let bin = generated(&dir);
    for (who, exe, engine) in [("interp", &tla_mc, Some("interp")), ("closure", &tla_mc, Some("closure")), ("generated", &bin, None)] {
        let mut cmd = Command::new(exe);
        cmd.current_dir(&dir);
        if let Some(e) = engine {
            cmd.args(["-engine", e]);
        }
        let out = run(cmd.args(["-workers", "2", "-metadir", dir.join(format!("md-{who}")).to_str().unwrap(), "-config", "SelSeqBlock.cfg", "SelSeqBlock.tla"]));
        assert!(out.contains("No error has been found"), "{who}: {out}");
        assert!(out.contains(" 4 distinct states found"), "{who}: {out}");
    }
}
