//! [`GitBackend`] implemented by running the `git` command line.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::{ChangeStatus, FileChange, GitBackend, GitError};

/// Runs `git` in one repository with fixed, safe options (SPEC §11.3).
#[derive(Debug, Clone)]
pub struct GitCli {
    root: PathBuf,
}

impl GitCli {
    /// Opens the repository that contains `path`.
    pub fn open(path: &Path) -> Result<Self, GitError> {
        let probe = Self {
            root: path.to_path_buf(),
        };
        let top = probe.run(&["rev-parse", "--show-toplevel"])?;
        let top = String::from_utf8_lossy(&top).trim().to_string();
        if top.is_empty() {
            return Err(GitError::new(format!(
                "`{}` is not inside a git work tree",
                path.display()
            )));
        }
        Ok(Self {
            root: PathBuf::from(top),
        })
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&self.root)
            .args(["-c", "core.quotepath=off", "-c", "core.autocrlf=false"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env_remove("GIT_EXTERNAL_DIFF");
        command
    }

    /// Runs git and returns stdout; a non-zero exit is an error.
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, GitError> {
        let output = self
            .command()
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| GitError::new(format!("cannot run git: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(GitError::new(format!(
                "`git {}` failed: {}",
                args.join(" "),
                stderr.trim()
            )));
        }
        Ok(output.stdout)
    }

    /// Runs git and reports only whether it succeeded.
    fn succeeds(&self, args: &[&str]) -> bool {
        self.command()
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Feeds `input` to git's stdin from another thread while reading stdout,
    /// so large batches cannot deadlock on full pipes.
    fn run_with_input<T>(
        &self,
        args: &[&str],
        input: Vec<u8>,
        read: impl FnOnce(&mut dyn BufRead) -> Result<T, GitError>,
    ) -> Result<T, GitError> {
        let mut child = self
            .command()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| GitError::new(format!("cannot run git: {e}")))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let result = std::thread::scope(|scope| {
            let writer = scope.spawn(move || {
                // A write error means git exited early; its status says why.
                let _ = stdin.write_all(&input);
            });
            let result = read(&mut BufReader::new(stdout));
            let _ = writer.join();
            result
        });
        let output = child
            .wait_with_output()
            .map_err(|e| GitError::new(format!("git failed: {e}")))?;
        if !output.status.success() {
            return Err(GitError::new(format!(
                "`git {}` failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        result
    }
}

impl GitBackend for GitCli {
    fn root(&self) -> &Path {
        &self.root
    }

    fn resolve_commit(&self, rev: &str) -> Result<String, GitError> {
        let spec = format!("{rev}^{{commit}}");
        let out = self
            .run(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &spec,
            ])
            .map_err(|_| GitError::new(format!("unknown revision `{rev}`")))?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    fn default_base(&self) -> Result<String, GitError> {
        if let Ok(out) = self.run(&["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"]) {
            let target = String::from_utf8_lossy(&out).trim().to_string();
            if let Some(branch) = target.strip_prefix("refs/remotes/") {
                return Ok(branch.to_string());
            }
        }
        for candidate in ["main", "master"] {
            let spec = format!("{candidate}^{{commit}}");
            if self.succeeds(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &spec,
            ]) {
                return Ok(candidate.to_string());
            }
        }
        Err(GitError::new(
            "cannot pick a base revision: `origin/HEAD`, `main` and `master` do not exist; pass --base",
        ))
    }

    fn merge_base(&self, a: &str, b: &str) -> Result<String, GitError> {
        let out = self
            .run(&["merge-base", "--end-of-options", a, b])
            .map_err(|_| GitError::new(format!("`{a}` and `{b}` have no common ancestor")))?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    fn changed_files(&self, base: &str, head: Option<&str>) -> Result<Vec<FileChange>, GitError> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--name-status",
            "-z",
            "-M",
            "--end-of-options",
            base,
        ];
        args.extend(head);
        let out = self.run(&args)?;
        let mut changes = parse_name_status(&out)?;
        if head.is_none() {
            let untracked = self.run(&["ls-files", "-z", "--others", "--exclude-standard"])?;
            changes.extend(split_nul(&untracked).map(|path| FileChange {
                status: ChangeStatus::Added,
                old_path: None,
                path,
            }));
        }
        changes.sort_by(|a, b| a.path.cmp(&b.path).then(a.old_path.cmp(&b.old_path)));
        Ok(changes)
    }

    fn list_files(&self, rev: Option<&str>) -> Result<Vec<String>, GitError> {
        let mut paths = match rev {
            Some(rev) => {
                let out = self.run(&[
                    "ls-tree",
                    "-r",
                    "-z",
                    "--full-tree",
                    "--end-of-options",
                    rev,
                ])?;
                // `<mode> SP <type> SP <object> TAB <path>`: regular blobs only
                // (no symlinks, no submodules).
                split_nul(&out)
                    .filter_map(|entry| {
                        let (meta, path) = entry.split_once('\t')?;
                        let mut parts = meta.split(' ');
                        let mode = parts.next()?;
                        let kind = parts.next()?;
                        (kind == "blob" && mode != "120000").then(|| path.to_string())
                    })
                    .collect::<Vec<_>>()
            }
            None => {
                let out = self.run(&[
                    "ls-files",
                    "-z",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                ])?;
                split_nul(&out)
                    .filter(|p| self.root.join(p).is_file())
                    .collect()
            }
        };
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    fn read_files(
        &self,
        rev: Option<&str>,
        paths: &[String],
    ) -> Result<Vec<Option<Vec<u8>>>, GitError> {
        let Some(rev) = rev else {
            return Ok(paths
                .iter()
                .map(|p| {
                    let full = self.root.join(p);
                    let is_link =
                        std::fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink());
                    if is_link {
                        None
                    } else {
                        std::fs::read(full).ok()
                    }
                })
                .collect());
        };
        // The batch protocol is line based: a path with a newline cannot be
        // requested and is reported as unreadable.
        let requested: Vec<&String> = paths.iter().filter(|p| !p.contains('\n')).collect();
        if requested.is_empty() {
            return Ok(vec![None; paths.len()]);
        }
        let mut input = Vec::new();
        for path in &requested {
            input.extend_from_slice(rev.as_bytes());
            input.push(b':');
            input.extend_from_slice(path.as_bytes());
            input.push(b'\n');
        }
        let read = self.run_with_input(&["cat-file", "--batch"], input, |out| {
            let mut contents = Vec::with_capacity(requested.len());
            for _ in &requested {
                let mut header = String::new();
                out.read_line(&mut header)
                    .map_err(|e| GitError::new(format!("cannot read git output: {e}")))?;
                let header = header.trim_end();
                // `<object> <type> <size>` or `<name> missing`.
                let mut parts = header.rsplitn(3, ' ');
                let (Some(size), Some(kind)) = (parts.next(), parts.next()) else {
                    return Err(GitError::new(format!("unexpected git output `{header}`")));
                };
                if size == "missing" || size == "ambiguous" {
                    contents.push(None);
                    continue;
                }
                let size: usize = size
                    .parse()
                    .map_err(|_| GitError::new(format!("unexpected git output `{header}`")))?;
                let mut body = vec![0; size + 1];
                out.read_exact(&mut body)
                    .map_err(|e| GitError::new(format!("cannot read git output: {e}")))?;
                body.pop();
                contents.push((kind == "blob").then_some(body));
            }
            Ok(contents)
        })?;
        let mut read = read.into_iter();
        Ok(paths
            .iter()
            .map(|p| {
                if p.contains('\n') {
                    None
                } else {
                    read.next().flatten()
                }
            })
            .collect())
    }

    fn generated_paths(
        &self,
        rev: Option<&str>,
        paths: &[String],
    ) -> Result<Vec<String>, GitError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let source = rev.map(|r| format!("--source={r}"));
        let mut args = vec!["check-attr", "-z", "--stdin"];
        args.extend(source.as_deref());
        args.extend(["linguist-generated", "linguist-vendored"]);
        let mut input = Vec::new();
        for path in paths {
            input.extend_from_slice(path.as_bytes());
            input.push(0);
        }
        let out = self.run_with_input(&args, input, |out| {
            let mut all = Vec::new();
            out.read_to_end(&mut all)
                .map_err(|e| GitError::new(format!("cannot read git output: {e}")))?;
            Ok(all)
        })?;
        // `<path> NUL <attribute> NUL <value> NUL`
        let fields: Vec<String> = split_nul(&out).collect();
        let mut generated: Vec<String> = fields
            .chunks(3)
            .filter(|c| c.len() == 3 && matches!(c[2].as_str(), "set" | "true"))
            .map(|c| c[0].clone())
            .collect();
        generated.sort();
        generated.dedup();
        Ok(generated)
    }
}

fn split_nul(bytes: &[u8]) -> impl Iterator<Item = String> + '_ {
    bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
}

/// Parses `git diff --name-status -z` output.
pub(crate) fn parse_name_status(out: &[u8]) -> Result<Vec<FileChange>, GitError> {
    let mut fields = split_nul(out);
    let mut changes = Vec::new();
    while let Some(status) = fields.next() {
        let mut path = || {
            fields
                .next()
                .ok_or_else(|| GitError::new("truncated `git diff --name-status` output"))
        };
        let change = match status.chars().next() {
            Some('A') => FileChange {
                status: ChangeStatus::Added,
                old_path: None,
                path: path()?,
            },
            Some('D') => FileChange {
                status: ChangeStatus::Deleted,
                old_path: None,
                path: path()?,
            },
            Some('M' | 'T') => FileChange {
                status: ChangeStatus::Modified,
                old_path: None,
                path: path()?,
            },
            Some('R') => {
                let old = path()?;
                FileChange {
                    status: ChangeStatus::Renamed,
                    old_path: Some(old),
                    path: path()?,
                }
            }
            Some('C') => {
                let _source = path()?;
                FileChange {
                    status: ChangeStatus::Added,
                    old_path: None,
                    path: path()?,
                }
            }
            _ => {
                return Err(GitError::new(format!(
                    "unexpected `git diff` status `{status}`"
                )));
            }
        };
        changes.push(change);
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_status_with_renames() {
        let out = b"M\0src/a.ts\0R087\0old/b.ts\0new/b.ts\0D\0gone.py\0A\0x y.ts\0";
        let changes = parse_name_status(out).unwrap();
        assert_eq!(changes.len(), 4);
        assert_eq!(changes[1].status, ChangeStatus::Renamed);
        assert_eq!(changes[1].old_path.as_deref(), Some("old/b.ts"));
        assert_eq!(changes[1].path, "new/b.ts");
        assert_eq!(changes[3].path, "x y.ts");
        assert!(parse_name_status(b"X\0a\0").is_err());
    }
}
