use std::process::ExitCode;

use blastree_cli::{Cli, run};
use clap::Parser;

fn main() -> ExitCode {
    run(Cli::parse()).into()
}
