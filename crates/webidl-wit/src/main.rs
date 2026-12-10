use std::path::PathBuf;

use clap::Parser;

/// Generate WIT for the web platform from WebIDL.
#[derive(Parser)]
struct Args {
    /// WebIDL files, or directories of `.idl`/`.webidl` files.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// The `[Global]` interface to target.
    #[arg(long, default_value = "Window")]
    global: String,
    /// Where to write the WIT. Defaults to stdout.
    #[arg(short, long)]
    output: Option<PathBuf>,
}

fn main() {
    let args = Args::parse();
    println!(
        "inputs={:?} global={} output={:?}",
        args.inputs, args.global, args.output
    );
}
