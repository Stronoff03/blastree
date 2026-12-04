//! Helpers shared by the end-to-end tests: real git repositories built from
//! `tests/fixtures/graph/<scenario>` with fixed authors and dates, so commit
//! SHAs are the same on every machine.

#![allow(dead_code)]

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn fixture(scenario: &str) -> PathBuf {
    workspace_root().join("tests/fixtures/graph").join(scenario)
}

/// Settings that make git ignore the machine's configuration.
pub fn isolate<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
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

pub struct Repo {
    pub dir: PathBuf,
    pub home: PathBuf,
}

impl Repo {
    /// An empty repository in a fresh directory named after the test.
    pub fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(env!("CARGO_CRATE_NAME"))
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
    pub fn scenario(scenario: &str) -> Self {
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

    pub fn git(&self, args: &[&str]) -> String {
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

    pub fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    pub fn write(&self, path: &str, contents: &str) {
        let path = self.dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    /// Removes everything but `.git`.
    pub fn clear(&self) {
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

    pub fn copy_tree(&self, from: &Path) {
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
                    // Not `fs::copy`: on Windows it keeps the source's mtime,
                    // and a same-size file with an old mtime looks unchanged
                    // to git's index.
                    std::fs::write(&target, std::fs::read(&path).unwrap()).unwrap();
                }
            }
        }
    }

    pub fn blastree(&self, args: &[&str]) -> Output {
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
    pub fn analyze(&self, args: &[&str], code: i32) -> String {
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
