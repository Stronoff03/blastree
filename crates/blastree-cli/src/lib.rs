//! Command-line front end for Blastree.
//!
//! The binary is named `blastree`. Argument parsing and command dispatch live in
//! this library part so integration tests and future front ends can reuse them.

mod config;
mod pipeline;

use std::path::{Path, PathBuf};

use blastree_git::{GitCli, HeadSpec, IngestRequest, ingest};
use blastree_report::{
    AnalysisReport, ReportOptions, render_json, render_markdown, render_sarif, render_terminal,
};
use clap::{Args, Parser, Subcommand, ValueEnum};

pub use config::Config;
pub use pipeline::{Settings, analyze_files, analyze_snapshot};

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
}

/// Output format written to stdout (or `--output`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Terminal,
    Json,
    Markdown,
    Sarif,
}

#[derive(Debug, Args)]
pub struct AnalyzeArgs {
    /// Path inside the repository to analyze.
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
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
    pub output: OutputArgs,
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

/// Runs a parsed command and returns the process exit status.
pub fn run(cli: Cli) -> ExitStatus {
    let result = match cli.command {
        Command::Analyze(args) => run_analyze(&args),
        Command::Diff(args) => run_diff(&args),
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

fn run_analyze(args: &AnalyzeArgs) -> Result<ExitStatus, String> {
    let git = GitCli::open(&args.repo).map_err(|e| e.to_string())?;
    let config = Config::load(
        args.config.as_deref(),
        Some(&git_root(&git).join(config::FILE_NAME)),
    )?;
    let settings = settings(&config, args.max_blast_depth);
    let head = if args.working_tree {
        HeadSpec::WorkingTree
    } else {
        HeadSpec::Revision(args.head.clone())
    };
    let policy = settings.policy.clone();
    let wanted = move |path: &str| pipeline::wanted(path, &policy);
    let snapshot = ingest(
        &git,
        &IngestRequest {
            base: args.base.as_deref(),
            head,
            exclude: &config.analysis.exclude,
            wanted: &wanted,
        },
    )
    .map_err(|e| e.to_string())?;
    let report = analyze_snapshot(&snapshot, &settings)?;
    write_outputs(&report, &args.output, &config.report_options())?;

    let fail_on_breaking = args.fail_on_breaking || config.gates.fail_on_breaking == Some(true);
    let max_risk_score = args.max_risk_score.or(config.gates.max_risk_score);
    Ok(gate(&report, fail_on_breaking, max_risk_score))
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
