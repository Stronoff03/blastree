//! `blastree github`: the GitHub Actions mode (SPEC §10). Analyzes a pull
//! request, then updates one PR comment, creates a check run with
//! annotations, writes the job summary and step outputs. When the token
//! cannot write (fork pull requests), the report goes to the job summary
//! and the findings become workflow command annotations.

mod api;

use std::{io::Write as _, path::Path};

use blastree_report::{
    ANNOTATIONS_PER_REQUEST, AnalysisReport, Annotation, MARKER, ReportOptions, annotations,
    escape_data, render_markdown, workflow_commands,
};
use serde::{Deserialize, Serialize};

pub use api::{Api, ApiError};

/// Comment author used when the token cannot read its own user (the
/// `GITHUB_TOKEN` of Actions).
pub const ACTIONS_BOT: &str = "github-actions[bot]";

/// GitHub's limit for a check run summary.
const MAX_SUMMARY_CHARS: usize = 65_535;

/// The parts of a `pull_request` event payload Blastree reads.
#[derive(Debug, Clone, Deserialize)]
pub struct Event {
    pub pull_request: Option<PullRequest>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub base: Branch,
    pub head: Branch,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Branch {
    pub sha: String,
    #[serde(rename = "ref")]
    pub ref_name: String,
    /// `null` when the head fork was deleted.
    pub repo: Option<Repository>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Repository {
    pub full_name: String,
}

impl PullRequest {
    /// `owner/repo` the pull request targets.
    pub fn repository(&self) -> Option<&str> {
        self.base.repo.as_ref().map(|r| r.full_name.as_str())
    }

    /// Head and base live in different repositories: the token is read-only.
    pub fn is_fork(&self) -> bool {
        match (&self.head.repo, &self.base.repo) {
            (Some(head), Some(base)) => head.full_name != base.full_name,
            _ => true,
        }
    }
}

pub fn read_event(path: &Path) -> Result<PullRequest, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read the event file {}: {e}", path.display()))?;
    let event: Event = serde_json::from_str(&text)
        .map_err(|e| format!("invalid event file {}: {e}", path.display()))?;
    event.pull_request.ok_or_else(|| {
        "the event has no pull request; run `blastree github` on `pull_request` events".to_string()
    })
}

/// Everything the publishing step needs besides the report.
pub struct Target<'a> {
    pub api: Option<&'a Api>,
    pub pull_request: &'a PullRequest,
    pub repository: &'a str,
    pub comment: bool,
    pub annotations: bool,
    /// `success`, `neutral` or `failure`.
    pub conclusion: &'static str,
    pub options: &'a ReportOptions,
}

/// What reached GitHub; anything else went to the fallback.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Published {
    pub comment: bool,
    pub check_run: bool,
}

/// Check run conclusion (SPEC §10.5).
pub fn conclusion(report: &AnalysisReport, gate_failed: bool) -> &'static str {
    if gate_failed {
        "failure"
    } else if report.has_breaking() {
        "neutral"
    } else {
        "success"
    }
}

/// Logs an API problem as a warning annotation; it never fails the job.
fn warn(out: &mut dyn std::io::Write, what: &str, error: &ApiError) {
    let hint = if error.is_permission() {
        " (the token may lack permission; fork pull requests get a read-only token)"
    } else {
        ""
    };
    let _ = writeln!(
        out,
        "::warning title=Blastree::{}",
        escape_data(&format!(
            "Could not {what}: {error}{hint}. The report is in the job summary."
        ))
    );
}

/// Updates the Blastree comment or creates it.
fn upsert_comment(api: &Api, repo: &str, number: u64, body: &str) -> Result<(), ApiError> {
    let author = match api.current_user() {
        Ok(user) => user.login,
        Err(e) if e.is_permission() => ACTIONS_BOT.to_string(),
        Err(e) => return Err(e),
    };
    let existing = api.issue_comments(repo, number)?.into_iter().find(|c| {
        c.user.as_ref().is_some_and(|u| u.login == author)
            && c.body.as_deref().is_some_and(|b| b.starts_with(MARKER))
    });
    match existing {
        Some(comment) => api.update_comment(repo, comment.id, body)?,
        None => api.create_comment(repo, number, body)?,
    };
    Ok(())
}

#[derive(Serialize)]
struct CheckRunOutput<'a> {
    title: &'a str,
    summary: &'a str,
    annotations: &'a [Annotation],
}

#[derive(Serialize)]
struct CreateCheckRun<'a> {
    name: &'static str,
    head_sha: &'a str,
    status: &'static str,
    conclusion: &'static str,
    output: CheckRunOutput<'a>,
}

#[derive(Serialize)]
struct UpdateCheckRun<'a> {
    output: CheckRunOutput<'a>,
}

pub fn check_run_title(report: &AnalysisReport) -> String {
    let c = &report.stats.changes_by_category;
    format!(
        "Risk {}/100 ({}): {} breaking, {} behavioral",
        report.risk.score,
        report.risk.band.as_str(),
        c.breaking_api,
        c.behavioral
    )
}

/// Creates the check run with the first 50 annotations and adds the rest
/// 50 at a time.
fn create_check_run(
    api: &Api,
    repo: &str,
    head_sha: &str,
    conclusion: &'static str,
    report: &AnalysisReport,
    options: &ReportOptions,
) -> Result<(), ApiError> {
    let title = check_run_title(report);
    let summary = render_markdown(
        report,
        &ReportOptions {
            max_comment_chars: options.max_comment_chars.min(MAX_SUMMARY_CHARS),
            ..options.clone()
        },
    );
    let all = annotations(report);
    let mut batches = all.chunks(ANNOTATIONS_PER_REQUEST);
    let first = batches.next().unwrap_or(&[]);
    let run = api.create_check_run(
        repo,
        &CreateCheckRun {
            name: "Blastree",
            head_sha,
            status: "completed",
            conclusion,
            output: CheckRunOutput {
                title: &title,
                summary: &summary,
                annotations: first,
            },
        },
    )?;
    for batch in batches {
        api.update_check_run(
            repo,
            run.id,
            &UpdateCheckRun {
                output: CheckRunOutput {
                    title: &title,
                    summary: &summary,
                    annotations: batch,
                },
            },
        )?;
    }
    Ok(())
}

/// Publishes the report; API failures become warnings and fallbacks.
/// `log` receives workflow commands (the job's stdout).
pub fn publish(
    report: &AnalysisReport,
    target: &Target<'_>,
    log: &mut dyn std::io::Write,
) -> Published {
    let mut published = Published::default();
    let pr = target.pull_request;
    let api = if pr.is_fork() {
        let _ = writeln!(
            log,
            "::notice title=Blastree::{}",
            escape_data(
                "Pull request from a fork: the token is read-only, so the report is in the job summary and findings are shown as annotations of this step."
            )
        );
        None
    } else {
        target.api
    };

    if target.comment
        && let Some(api) = api
    {
        let body = render_markdown(report, target.options);
        match upsert_comment(api, target.repository, pr.number, &body) {
            Ok(()) => published.comment = true,
            Err(e) => warn(log, "update the pull request comment", &e),
        }
    }
    if target.annotations {
        if let Some(api) = api {
            match create_check_run(
                api,
                target.repository,
                &pr.head.sha,
                target.conclusion,
                report,
                target.options,
            ) {
                Ok(()) => published.check_run = true,
                Err(e) => warn(log, "create the check run", &e),
            }
        }
        if !published.check_run {
            let _ = log.write_all(workflow_commands(report).as_bytes());
        }
    }
    published
}

/// `key=value` lines for `$GITHUB_OUTPUT`.
pub fn step_outputs(report: &AnalysisReport, report_json: Option<&Path>) -> String {
    let mut out = format!(
        "risk-score={}\nrisk-band={}\nbreaking-count={}\n",
        report.risk.score,
        report.risk.band.as_str(),
        report.stats.changes_by_category.breaking_api
    );
    if let Some(path) = report_json {
        out.push_str(&format!("report-json={}\n", path.display()));
    }
    out
}

/// Appends to a file named by the runner (`$GITHUB_STEP_SUMMARY`,
/// `$GITHUB_OUTPUT`).
pub fn append(path: &Path, text: &str) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(head: Option<&str>, base: &str) -> PullRequest {
        let repo = |name: &str| Repository {
            full_name: name.to_string(),
        };
        PullRequest {
            number: 1,
            base: Branch {
                sha: "b".into(),
                ref_name: "main".into(),
                repo: Some(repo(base)),
            },
            head: Branch {
                sha: "h".into(),
                ref_name: "feature".into(),
                repo: head.map(repo),
            },
        }
    }

    #[test]
    fn detects_forks() {
        assert!(!pr(Some("o/r"), "o/r").is_fork());
        assert!(pr(Some("fork/r"), "o/r").is_fork());
        assert!(pr(None, "o/r").is_fork());
    }

    #[test]
    fn reads_the_event_payload() {
        let dir = std::env::temp_dir().join(format!("blastree-event-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("event.json");
        std::fs::write(
            &path,
            r#"{"action":"opened","pull_request":{"number":7,"base":{"sha":"aaa","ref":"main","repo":{"full_name":"o/r"}},"head":{"sha":"bbb","ref":"topic","repo":{"full_name":"o/r"}}}}"#,
        )
        .unwrap();
        let pr = read_event(&path).unwrap();
        assert_eq!(pr.number, 7);
        assert_eq!(pr.head.sha, "bbb");
        assert_eq!(pr.repository(), Some("o/r"));

        std::fs::write(&path, r#"{"ref":"refs/heads/main"}"#).unwrap();
        assert!(read_event(&path).unwrap_err().contains("no pull request"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
