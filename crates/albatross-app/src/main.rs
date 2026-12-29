#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod daemon;
mod feedback;
mod tray;
mod ui;

slint::include_modules!();

use clap::Parser;

fn main() {
    let cli = cli::Cli::parse();
    if let Err(err) = cli.execute() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
