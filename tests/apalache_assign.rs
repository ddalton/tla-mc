//! Apalache's `:=` (`__x := __e == __x = __e` in Apalache.tla), which
//! Quint's TLA+ output uses for every assignment: a user-defined infix
//! operator that assigns in an action, and, defined as `=` of its two
//! parameters, compiles as `=` itself, to the same generated code.

use std::path::{Path, PathBuf};
use std::process::Command;

fn spec(name: &str, assign: &str) -> String {
    format!(
        "---- MODULE {name} ----\nEXTENDS Integers\nVARIABLES x, y\n\
         __x := __e == __x = __e\n\
         Init == x {assign} 0 /\\ y {assign} 0\n\
         Next == x < 3 /\\ x' {assign} x + 1 /\\ y' {assign} y + x\n\
         Inv == y = ((x - 1) * x) \\div 2\n====\n"
    )
}

const CFG: &str = "INIT Init\nNEXT Next\nCHECK_DEADLOCK FALSE\nINVARIANT Inv\n";

fn run(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_tla-mc")).current_dir(dir).args(args).output().expect("spawn");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

#[test]
fn colon_equals_assigns_and_compiles_as_equals() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("apalache-assign");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, assign) in [("Assign", ":="), ("Equals", "=")] {
        std::fs::write(dir.join(format!("{name}.tla")), spec(name, assign)).unwrap();
        std::fs::write(dir.join(format!("{name}.cfg")), CFG).unwrap();
    }
    for engine in ["interp", "closure"] {
        let md = dir.join(format!("md-{engine}"));
        let out = run(&dir, &["-engine", engine, "-workers", "2", "-metadir", md.to_str().unwrap(), "Assign.tla"]);
        assert!(out.contains("No error has been found"), "{engine}: {out}");
        assert!(out.contains(" 4 distinct states found"), "{engine}: {out}");
    }
    // the same generated checker but for the module's name and source hash
    let main = |name: &str| -> String {
        let out_dir: PathBuf = dir.join(format!("gen-{name}"));
        let out = run(&dir, &["-codegen", out_dir.to_str().unwrap(), &format!("{name}.tla")]);
        let src = std::fs::read_to_string(out_dir.join("src/main.rs")).unwrap_or_else(|_| panic!("codegen failed: {out}"));
        src.lines().filter(|l| !l.contains("source_hash")).collect::<Vec<_>>().join("\n")
    };
    assert_eq!(main("Assign"), main("Equals"), "`:=` must compile to what `=` compiles to");
}
