mod bindings;
mod extras;
mod names;

use std::{fs, path::PathBuf};

use anyhow::{Context, Result};
use clap::Parser;
use webidl_wit::metadata::Metadata;

/// Generate Rust bindings from the output of webidl-wit.
#[derive(Parser)]
struct Args {
    /// Path to `web.wit`.
    wit: PathBuf,
    /// Path to `metadata.json`.
    metadata: PathBuf,
    /// Directory to write the generated crate to.
    #[arg(short, long)]
    output: PathBuf,
}

fn main() -> Result<()> {
    let args = Args::parse();

    let wit = fs::read_to_string(&args.wit)
        .with_context(|| format!("failed to read {}", args.wit.display()))?;
    let json = fs::read_to_string(&args.metadata)
        .with_context(|| format!("failed to read {}", args.metadata.display()))?;
    let metadata: Metadata = serde_json::from_str(&json)?;

    let raw = bindings::run_wit_bindgen(&args.wit, &wit, &metadata)?;
    let patched = bindings::patch(&raw, &wit, &metadata);

    let src = args.output.join("src");
    fs::create_dir_all(&src)?;
    fs::write(
        args.output.join("Cargo.toml"),
        include_str!("../templates/Cargo.toml"),
    )?;
    fs::write(src.join("lib.rs"), include_str!("../templates/lib.rs"))?;
    fs::write(src.join("bindings.rs"), patched)?;
    fs::write(src.join("extras.rs"), extras::generate(&metadata))?;

    Ok(())
}
