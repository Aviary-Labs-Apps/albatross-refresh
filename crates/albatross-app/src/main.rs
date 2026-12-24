mod cli;
mod daemon;
mod tray;

use clap::Parser;

fn main() {
    let cli = cli::Cli::parse();
    if let Err(err) = cli.execute() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
