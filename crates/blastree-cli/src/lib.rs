//! Command-line front end for Blastree.
//!
//! The binary is named `blastree`. Argument parsing and command dispatch live in
//! this library part so integration tests and future front ends can reuse them.

mod config;
pub mod github;
mod pipeline;

use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use blastree_git::{GitCli, HeadSpec, IngestRequest, ingest};
use blastree_report::{
    AnalysisReport, ReportOptions, render_json, render_markdown, render_sarif, render_terminal,
};
use clap::{Args, Parser, Subcommand, ValueEnum};

pub use blastree_engine::{Settings, analyze_files};
pub use config::Config;
pub use pipeline::analyze_snapshot;

/// Process exit status, as defined in `docs/SPEC.tr.md` §9.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStatus {
    /// The analysis succeeded and no enabled gate was triggered.
    Success,
    /// An enabled gate was triggered: a breaking API change with
    /// `fail_on_breaking`, or a risk score above `max_risk_score`.
    GateFailed,
    /// Invalid arguments or configuration, a git failure, or a runtime error.
    Error,
}

impl ExitStatus {
    /// The numeric process exit code.
    pub fn code(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::GateFailed => 1,
            Self::Error => 2,
        }
    }
}

impl From<ExitStatus> for std::process::ExitCode {
    fn from(status: ExitStatus) -> Self {
        Self::from(status.code())
    }
}

/// Semantic diff and blast radius analysis for pull requests.
#[derive(Debug, Parser)]
#[command(name = "blastree", version)]
pub struct Cli {
    /// The command to run.
    #[command(subcommand)]
    pub command: Command,
}

/// Top-level subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Analyze the changes between two revisions of a git repository.
    Analyze(AnalyzeArgs),
    /// Compare two files directly, without a call graph.
    Diff(DiffArgs),
    /// GitHub Actions mode: analyze the event's pull request, update the PR
    /// comment, create a check run and write the job summary.
    Github(GithubArgs),
}

/// Output format written to stdout (or `--output`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Terminal,
    Json,
    Markdown,
    Sarif,
}

/// Flags shared by `analyze` and `github`.
#[derive(Debug, Args)]
pub struct AnalysisArgs {
    /// Path inside the repository to analyze.
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// Configuration file; defaults to `.blastree.toml` in the repository root.
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Exit with 1 when a breaking API change is found.
    #[arg(long)]
    pub fail_on_breaking: bool,
    /// Exit with 1 when the risk score is above this value.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    pub max_risk_score: Option<u8>,
    /// Maximum call chain length of the blast radius.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pub max_blast_depth: Option<u32>,
}

#[derive(Debug, Args)]
pub struct AnalyzeArgs {
    /// Base revision; defaults to origin/HEAD's branch, else main, else
    /// master. The comparison starts at merge-base(base, head).
    #[arg(long)]
    pub base: Option<String>,
    /// Head revision.
    #[arg(long, default_value = "HEAD", conflicts_with = "working_tree")]
    pub head: String,
    /// Compare the working tree (uncommitted and untracked, not ignored
    /// files) instead of a head revision.
    #[arg(long)]
    pub working_tree: bool,
    #[command(flatten)]
    pub analysis: AnalysisArgs,
    #[command(flatten)]
    pub output: OutputArgs,
}

#[derive(Debug, Args)]
pub struct OutputArgs {
    /// Format written to stdout or `--output`.
    #[arg(long, value_enum, default_value_t = Format::Terminal)]
    pub format: Format,
    /// Write the `--format` output to this file instead of stdout.
    #[arg(long)]
    pub output: Option<PathBuf>,
    /// Also write the JSON report to this file.
    #[arg(long)]
    pub out_json: Option<PathBuf>,
    /// Also write the Markdown report to this file.
    #[arg(long)]
    pub out_markdown: Option<PathBuf>,
    /// Also write the SARIF 2.1.0 log to this file.
    #[arg(long)]
    pub out_sarif: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct DiffArgs {
    /// The old version of the file.
    pub old: PathBuf,
    /// The new version of the file.
    pub new: PathBuf,
    #[command(flatten)]
    pub output: OutputArgs,
    /// Configuration file (`[analysis]` and `[report]` apply).
    #[arg(long)]
    pub config: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct GithubArgs {
    /// Event payload; defaults to `$GITHUB_EVENT_PATH`.
    #[arg(long)]
    pub event_path: Option<PathBuf>,
    /// Environment variable that holds the API token.
    #[arg(long, default_value = "GITHUB_TOKEN")]
    pub token_env: String,
    /// Do not create or update the pull request comment.
    #[arg(long)]
    pub no_comment: bool,
    /// Do not create a check run or annotations.
    #[arg(long)]
    pub no_annotations: bool,
    #[command(flatten)]
    pub analysis: AnalysisArgs,
    #[command(flatten)]
    pub output: OutputArgs,
}

/// Runs a parsed command and returns the process exit status.
pub fn run(cli: Cli) -> ExitStatus {
    let result = match cli.command {
        Command::Analyze(args) => run_analyze(&args),
        Command::Diff(args) => run_diff(&args),
        Command::Github(args) => run_github(&args),
    };
    match result {
        Ok(status) => status,
        Err(message) => {
            eprintln!("blastree: error: {message}");
            ExitStatus::Error
        }
    }
}

fn settings(config: &Config, max_depth: Option<u32>) -> Settings {
    Settings {
        policy: config.policy(),
        parse: config.parse_options(),
        diff: config.diff_options(),
        graph: config.graph_options(max_depth),
    }
}

/// Reads the revisions from git and runs the analysis. `git_hint` is added
/// to git errors.
fn analyze_repo(
    args: &AnalysisArgs,
    base: Option<&str>,
    head: HeadSpec,
    git_hint: &str,
) -> Result<(AnalysisReport, Config), String> {
    let git = GitCli::open(&args.repo).map_err(|e| e.to_string())?;
    let config = Config::load(
        args.config.as_deref(),
        Some(&git_root(&git).join(config::FILE_NAME)),
    )?;
    let settings = settings(&config, args.max_blast_depth);
    let policy = settings.policy.clone();
    let wanted = move |path: &str| blastree_engine::wanted(path, &policy);
    let snapshot = ingest(
        &git,
        &IngestRequest {
            base,
            head,
            exclude: &config.analysis.exclude,
            wanted: &wanted,
        },
    )
    .map_err(|e| format!("{e}{git_hint}"))?;
    let report = analyze_snapshot(&snapshot, &settings)?;
    Ok((report, config))
}

fn gate_status(report: &AnalysisReport, args: &AnalysisArgs, config: &Config) -> ExitStatus {
    let fail_on_breaking = args.fail_on_breaking || config.gates.fail_on_breaking == Some(true);
    let max_risk_score = args.max_risk_score.or(config.gates.max_risk_score);
    gate(report, fail_on_breaking, max_risk_score)
}

fn run_analyze(args: &AnalyzeArgs) -> Result<ExitStatus, String> {
    let head = if args.working_tree {
        HeadSpec::WorkingTree
    } else {
        HeadSpec::Revision(args.head.clone())
    };
    let (report, config) = analyze_repo(&args.analysis, args.base.as_deref(), head, "")?;
    write_outputs(&report, &args.output, &config.report_options())?;
    Ok(gate_status(&report, &args.analysis, &config))
}

/// A non-empty environment variable.
fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn run_github(args: &GithubArgs) -> Result<ExitStatus, String> {
    let event_path = args
        .event_path
        .clone()
        .or_else(|| env_var("GITHUB_EVENT_PATH").map(PathBuf::from))
        .ok_or("no event file: pass --event-path or set GITHUB_EVENT_PATH")?;
    let pr = github::read_event(&event_path)?;
    let repository = pr
        .repository()
        .map(String::from)
        .or_else(|| env_var("GITHUB_REPOSITORY"))
        .ok_or("the event names no repository and GITHUB_REPOSITORY is not set")?;

    let (mut report, config) = analyze_repo(
        &args.analysis,
        Some(&pr.base.sha),
        HeadSpec::Revision(pr.head.sha.clone()),
        " (check out the full history: actions/checkout with `fetch-depth: 0`)",
    )?;
    // Show branch names; the SHAs stay in the report.
    report.base.requested.clone_from(&pr.base.ref_name);
    report.head.requested.clone_from(&pr.head.ref_name);

    let mut options = config.report_options();
    let server = env_var("GITHUB_SERVER_URL").unwrap_or_else(|| "https://github.com".to_string());
    options.link_base = Some(format!(
        "{}/{repository}/blob/{}/",
        server.trim_end_matches('/'),
        pr.head.sha
    ));
    write_outputs(&report, &args.output, &options)?;
    let status = gate_status(&report, &args.analysis, &config);

    let token = env_var(&args.token_env);
    let api_url = env_var("GITHUB_API_URL").unwrap_or_else(|| "https://api.github.com".to_string());
    let api = token.as_deref().map(|t| github::Api::new(&api_url, t));
    let stdout = std::io::stdout();
    let mut log = stdout.lock();
    if api.is_none() {
        let _ = writeln!(
            log,
            "::warning title=Blastree::{}",
            blastree_report::escape_data(&format!(
                "${} is not set: the report is only in the job summary.",
                args.token_env
            ))
        );
    }
    github::publish(
        &report,
        &github::Target {
            api: api.as_ref(),
            pull_request: &pr,
            repository: &repository,
            comment: !args.no_comment,
            annotations: !args.no_annotations,
            conclusion: github::conclusion(&report, status == ExitStatus::GateFailed),
            options: &options,
        },
        &mut log,
    );
    let _ = log.flush();
    drop(log);

    if let Some(path) = env_var("GITHUB_STEP_SUMMARY") {
        github::append(Path::new(&path), &render_markdown(&report, &options))?;
    }
    if let Some(path) = env_var("GITHUB_OUTPUT") {
        github::append(
            Path::new(&path),
            &github::step_outputs(&report, args.output.out_json.as_deref()),
        )?;
    }
    Ok(status)
}

fn git_root(git: &GitCli) -> PathBuf {
    use blastree_git::GitBackend as _;
    git.root().to_path_buf()
}

fn run_diff(args: &DiffArgs) -> Result<ExitStatus, String> {
    let config = Config::load(args.config.as_deref(), None)?;
    let settings = settings(&config, None);
    let read = |path: &Path| {
        std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
    };
    let (old, new) = (read(&args.old)?, read(&args.new)?);
    let display = |path: &Path| path.to_string_lossy().replace('\\', "/");
    let report = analyze_files(
        &display(&args.new),
        (&display(&args.old), &old),
        (&display(&args.new), &new),
        &settings,
    )?;
    write_outputs(&report, &args.output, &config.report_options())?;
    Ok(ExitStatus::Success)
}

fn render(report: &AnalysisReport, format: Format, options: &ReportOptions) -> String {
    match format {
        Format::Terminal => render_terminal(report, options),
        Format::Json => render_json(report),
        Format::Markdown => render_markdown(report, options),
        Format::Sarif => render_sarif(report),
    }
}

fn write_outputs(
    report: &AnalysisReport,
    args: &OutputArgs,
    options: &ReportOptions,
) -> Result<(), String> {
    let write = |path: &Path, text: &str| {
        std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
    };
    for (path, format) in [
        (&args.out_json, Format::Json),
        (&args.out_markdown, Format::Markdown),
        (&args.out_sarif, Format::Sarif),
    ] {
        if let Some(path) = path {
            write(path, &render(report, format, options))?;
        }
    }
    let main = render(report, args.format, options);
    match &args.output {
        Some(path) => write(path, &main),
        None => {
            use std::io::Write as _;
            let mut stdout = std::io::stdout().lock();
            stdout
                .write_all(main.as_bytes())
                .and_then(|()| stdout.flush())
                .map_err(|e| format!("cannot write to stdout: {e}"))
        }
    }
}

/// Exit status from the gates (SPEC §9.2); explains a failure on stderr.
fn gate(report: &AnalysisReport, fail_on_breaking: bool, max_risk_score: Option<u8>) -> ExitStatus {
    let mut failed = false;
    if fail_on_breaking && report.has_breaking() {
        eprintln!(
            "blastree: gate failed: {} breaking API change(s)",
            report.stats.changes_by_category.breaking_api
        );
        failed = true;
    }
    if let Some(max) = max_risk_score
        && report.risk.score > max
    {
        eprintln!(
            "blastree: gate failed: risk score {} is above {max}",
            report.risk.score
        );
        failed = true;
    }
    if failed {
        ExitStatus::GateFailed
    } else {
        ExitStatus::Success
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn exit_codes_match_spec() {
        assert_eq!(ExitStatus::Success.code(), 0);
        assert_eq!(ExitStatus::GateFailed.code(), 1);
        assert_eq!(ExitStatus::Error.code(), 2);
    }
}
