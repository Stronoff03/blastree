//! End-to-end tests of `blastree analyze` and `blastree diff` on real git
//! repositories built from `tests/fixtures/graph/<scenario>` (SPEC §12.3,
//! §12.4).
//!
//! The base side (`common` + `base`) is committed on `main`, the head side
//! (`common` + `head`) on `feature`. Author, committer and dates are fixed,
//! so commit SHAs (and the snapshots that show them) are stable. To review
//! changed snapshots, run with `INSTA_UPDATE=always` and inspect the `.snap`
//! files.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

const SCENARIOS: &[&str] = &[
    "moved_export",
    "moved_export_reexported",
    "python_package",
    "ts_confidence",
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture(scenario: &str) -> PathBuf {
    workspace_root().join("tests/fixtures/graph").join(scenario)
}

/// Settings that make git ignore the machine's configuration.
fn isolate<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", home.join("gitconfig"))
        .env("HOME", home)
        .env("GIT_AUTHOR_NAME", "Blastree Test")
        .env("GIT_AUTHOR_EMAIL", "test@blastree.invalid")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+00:00")
        .env("GIT_COMMITTER_NAME", "Blastree Test")
        .env("GIT_COMMITTER_EMAIL", "test@blastree.invalid")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+00:00")
}

struct Repo {
    dir: PathBuf,
    home: PathBuf,
}

impl Repo {
    /// An empty repository in a fresh directory named after the test.
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("analyze")
            .join(name);
        if root.exists() {
            std::fs::remove_dir_all(&root).unwrap();
        }
        let dir = root.join("repo");
        let home = root.join("home");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("gitconfig"), "").unwrap();
        let repo = Self { dir, home };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo
    }

    /// Base on `main`, head on `feature` (checked out).
    fn scenario(scenario: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let repo = Self::new(&format!("{scenario}-{n}"));
        let root = fixture(scenario);
        repo.copy_tree(&root.join("common"));
        repo.copy_tree(&root.join("base"));
        repo.commit("base");
        repo.git(&["checkout", "-q", "-b", "feature"]);
        repo.clear();
        repo.copy_tree(&root.join("common"));
        repo.copy_tree(&root.join("head"));
        repo.commit("head");
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let output = isolate(&mut Command::new("git"), &self.home)
            .arg("-C")
            .arg(&self.dir)
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    fn write(&self, path: &str, contents: &str) {
        let path = self.dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    /// Removes everything but `.git`.
    fn clear(&self) {
        for entry in std::fs::read_dir(&self.dir).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if path.is_dir() {
                std::fs::remove_dir_all(path).unwrap();
            } else {
                std::fs::remove_file(path).unwrap();
            }
        }
    }

    fn copy_tree(&self, from: &Path) {
        if !from.exists() {
            return;
        }
        let mut stack = vec![from.to_path_buf()];
        while let Some(current) = stack.pop() {
            for entry in std::fs::read_dir(&current).unwrap() {
                let path = entry.unwrap().path();
                let target = self.dir.join(path.strip_prefix(from).unwrap());
                if path.is_dir() {
                    std::fs::create_dir_all(&target).unwrap();
                    stack.push(path);
                } else {
                    // Not s::copy: on Windows it keeps the source's mtime,
                    // and a same-size file with an old mtime looks unchanged
                    // to git's index.
                    std::fs::write(&target, std::fs::read(&path).unwrap()).unwrap();
                }
            }
        }
    }

    fn blastree(&self, args: &[&str]) -> Output {
        isolate(
            &mut Command::new(env!("CARGO_BIN_EXE_blastree")),
            &self.home,
        )
        .current_dir(&self.dir)
        .args(args)
        .output()
        .expect("blastree runs")
    }

    /// Runs `analyze --base main` with `args`; asserts the exit code.
    fn analyze(&self, args: &[&str], code: i32) -> String {
        let mut all = vec!["analyze", "--base", "main"];
        all.extend_from_slice(args);
        let output = self.blastree(&all);
        assert_eq!(
            output.status.code(),
            Some(code),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

fn assert_valid_sarif(sarif: &str) {
    let schema_text = std::fs::read_to_string(
        workspace_root().join("tests/fixtures/sarif/sarif-schema-2.1.0.json"),
    )
    .unwrap();
    let schema: serde_json::Value = serde_json::from_str(&schema_text).unwrap();
    let instance: serde_json::Value = serde_json::from_str(sarif).unwrap();
    let validator = jsonschema::validator_for(&schema).expect("the SARIF schema compiles");
    let errors: Vec<String> = validator
        .iter_errors(&instance)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect();
    assert!(
        errors.is_empty(),
        "SARIF does not match the schema: {errors:#?}"
    );
}

#[test]
fn markdown_and_sarif_for_every_scenario() {
    for scenario in SCENARIOS {
        let repo = Repo::scenario(scenario);
        let markdown = repo.analyze(&["--format", "markdown"], 0);
        insta::assert_snapshot!(format!("{scenario}_markdown"), markdown);
        let sarif = repo.analyze(&["--format", "sarif"], 0);
        assert_valid_sarif(&sarif);
        insta::assert_snapshot!(format!("{scenario}_sarif"), sarif);
    }
}

#[test]
fn json_and_terminal_output() {
    let repo = Repo::scenario("ts_confidence");
    insta::assert_snapshot!("ts_confidence_json", repo.analyze(&["--format", "json"], 0));
    insta::assert_snapshot!("ts_confidence_terminal", repo.analyze(&[], 0));
}

/// SPEC §12.4: the same input gives byte-identical output, also through the
/// `--out-*` files.
#[test]
fn output_is_deterministic() {
    let repo = Repo::scenario("python_package");
    let out = repo.home.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let json_path = out.join("report.json");
    let sarif_path = out.join("report.sarif");
    let md_path = out.join("report.md");
    let first = repo.analyze(
        &[
            "--format",
            "json",
            "--out-json",
            json_path.to_str().unwrap(),
            "--out-sarif",
            sarif_path.to_str().unwrap(),
            "--out-markdown",
            md_path.to_str().unwrap(),
        ],
        0,
    );
    for _ in 0..3 {
        assert_eq!(repo.analyze(&["--format", "json"], 0), first);
    }
    assert_eq!(std::fs::read_to_string(&json_path).unwrap(), first);
    assert_eq!(
        std::fs::read_to_string(&sarif_path).unwrap(),
        repo.analyze(&["--format", "sarif"], 0)
    );
    assert_eq!(
        std::fs::read_to_string(&md_path).unwrap(),
        repo.analyze(&["--format", "markdown"], 0)
    );
}

#[test]
fn gates_set_the_exit_code() {
    let repo = Repo::scenario("moved_export");
    let output = repo.blastree(&["analyze", "--base", "main", "--fail-on-breaking"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("gate failed"), "stderr: {stderr}");

    // Reexported: no breaking change, so the gate stays open.
    let repo = Repo::scenario("moved_export_reexported");
    repo.analyze(&["--fail-on-breaking"], 0);

    let repo = Repo::scenario("ts_confidence");
    repo.analyze(&["--max-risk-score", "10"], 1);
    repo.analyze(&["--max-risk-score", "100"], 0);

    // The configuration file enables the same gates.
    repo.write(".blastree.toml", "[gates]\nmax_risk_score = 10\n");
    repo.analyze(&[], 1);
}

#[test]
fn invalid_configuration_exits_with_2() {
    let repo = Repo::scenario("moved_export");
    repo.write(".blastree.toml", "[analysis]\nno_such_key = true\n");
    let output = repo.blastree(&["analyze", "--base", "main"]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("blastree: error: invalid configuration"),
        "stderr: {stderr}"
    );
}

#[test]
fn configuration_excludes_files() {
    let repo = Repo::scenario("moved_export");
    repo.write(
        ".blastree.toml",
        "[analysis]\nexclude = [\"src/pages/**\"]\n",
    );
    let json = repo.analyze(&["--format", "json"], 0);
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    let non_ast = report["non_ast_files"].as_array().unwrap();
    assert!(
        non_ast
            .iter()
            .any(|f| f["path"] == "src/pages/home.ts" && f["reason"] == "excluded"),
        "{non_ast:#?}"
    );
}

#[test]
fn working_tree_mode_includes_untracked_files() {
    let repo = Repo::new("working_tree");
    repo.write(
        "src/math.ts",
        "export function add(a: number, b: number) {\n  return a + b;\n}\n",
    );
    repo.write(
        "src/main.ts",
        "import { add } from \"./math\";\n\nexport function run() {\n  return add(1, 2);\n}\n",
    );
    repo.commit("base");
    repo.write(
        "src/math.ts",
        "export function add(a: number, b: number) {\n  return a - b;\n}\n",
    );
    repo.write("src/extra.ts", "export const answer = 42;\n");

    let json = repo.analyze(&["--working-tree", "--format", "json"], 0);
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(report["head"]["requested"], "WORKING_TREE");
    assert_eq!(report["head"]["sha"], serde_json::Value::Null);
    assert_eq!(report["stats"]["files_changed"], 2);
    let changes = report["changes"].as_array().unwrap();
    assert!(changes.iter().any(|c| c["file_path"] == "src/extra.ts"));
    let add = changes
        .iter()
        .find(|c| c["symbol"] == "add")
        .expect("`add` changed");
    assert_eq!(add["category"], "behavioral");
    let radius = report["blast_radius"].as_array().unwrap();
    assert!(
        radius
            .iter()
            .any(|r| r["definite"][0]["symbol"]["qualified_name"] == "run"),
        "{radius:#?}"
    );

    // `--head` and `--working-tree` exclude each other.
    let output = repo.blastree(&["analyze", "--working-tree", "--head", "HEAD"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn unknown_revision_exits_with_2() {
    let repo = Repo::scenario("moved_export");
    let output = repo.blastree(&["analyze", "--base", "no-such-branch"]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("blastree: error:"), "stderr: {stderr}");
}

#[test]
fn diff_command_compares_two_files() {
    let output = Command::new(env!("CARGO_BIN_EXE_blastree"))
        .current_dir(workspace_root().join("tests/fixtures/diff/condition_and_operators"))
        .args(["diff", "base/access.ts", "head/access.ts"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    insta::assert_snapshot!(
        "diff_condition_and_operators",
        String::from_utf8(output.stdout).unwrap()
    );
}
