use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use webidl_wit::{
    diagnostics::DiagnosticsBuilder,
    parse::{self, Source},
};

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

fn main() -> Result<()> {
    let args = Args::parse();

    // Get all WebIDL files from inputs
    let mut paths = Vec::new();
    for input in &args.inputs {
        if input.is_dir() {
            for entry in std::fs::read_dir(input)? {
                let path = entry?.path();
                if path
                    .extension()
                    .is_some_and(|ext| ext == "idl" || ext == "webidl")
                {
                    paths.push(path);
                }
            }
        } else {
            paths.push(input.clone());
        }
    }
    paths.sort();

    let mut sources = Vec::new();
    sources.push(Source {
        name: "prelude.webidl".into(),
        text: include_str!("prelude.webidl").into(),
    });
    for p in paths {
        let text = std::fs::read_to_string(&p)?;
        sources.push(Source {
            name: p.display().to_string(),
            text: text,
        });
    }

    let mut diagnostics = DiagnosticsBuilder::new();
    let mut defs = parse::webidl2ir(&sources, &mut diagnostics);
    // TODO: Ryan's code has something about DOMException here, why?

    Ok(())
}
