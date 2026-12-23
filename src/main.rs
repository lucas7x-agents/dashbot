use std::process::ExitCode;

use clap::Parser;
use dashbot::cli::{run, Cli};

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(err.exit_code().clamp(1, 255) as u8)
        }
    }
}
