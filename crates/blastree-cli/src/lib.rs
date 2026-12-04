//! Command-line front end for Blastree.
//!
//! The binary is named `blastree`. Argument parsing and command dispatch live in
//! this library part so integration tests and future front ends can reuse them.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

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
    Analyze,
    /// Compare two files directly, without a call graph.
    Diff {
        /// The old version of the file.
        old: PathBuf,
        /// The new version of the file.
        new: PathBuf,
    },
}

/// Runs a parsed command and returns the process exit status.
pub fn run(cli: Cli) -> ExitStatus {
    match cli.command {
        Command::Analyze => not_implemented("analyze"),
        Command::Diff { .. } => not_implemented("diff"),
    }
}

fn not_implemented(command: &str) -> ExitStatus {
    eprintln!("blastree: `{command}` is not implemented yet");
    ExitStatus::Error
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
