// Temporary until the commands that use these modules land (removed in a later track).
#[allow(dead_code)]
mod error;
#[allow(dead_code)]
mod output;
#[allow(dead_code)]
mod redact;

use clap::Parser;

/// Unofficial read-only command-line client for the AppMetrica API.
#[derive(Parser)]
#[command(name = "appmetrica-cli-rs", version, about)]
struct Cli {}

fn main() {
    Cli::parse();
    println!("appmetrica-cli-rs is under development; no commands are available yet.");
}
