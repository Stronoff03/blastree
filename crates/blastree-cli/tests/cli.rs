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
fn analyze_is_not_implemented_yet_and_exits_with_2() {
    let output = blastree(&["analyze"]);

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("not implemented yet"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn unknown_argument_exits_with_2() {
    let output = blastree(&["--no-such-flag"]);

    assert_eq!(output.status.code(), Some(2));
}
