//! End-to-end tests that run the compiled `blastree` binary.

use std::process::{Command, Output};

fn blastree(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_blastree"))
        .args(args)
        .output()
        .expect("failed to run the blastree binary")
}

#[test]
fn version_flag_prints_name_and_version() {
    let output = blastree(&["--version"]);

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout is not UTF-8");
    assert_eq!(
        stdout.trim_end(),
        format!("blastree {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn analyze_outside_a_repository_exits_with_2() {
    let dir = std::env::temp_dir().join(format!("blastree-no-repo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_blastree"))
        .args(["analyze", "--repo"])
        .arg(&dir)
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .output()
        .expect("failed to run the blastree binary");
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("blastree: error:"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn diff_of_a_missing_file_exits_with_2() {
    let output = blastree(&["diff", "no/such/old.ts", "no/such/new.ts"]);

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot read"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn unknown_argument_exits_with_2() {
    let output = blastree(&["--no-such-flag"]);

    assert_eq!(output.status.code(), Some(2));
}
