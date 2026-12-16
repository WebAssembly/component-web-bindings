use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::PathBuf,
};

use anyhow::Result;
use clap::Parser;
use webidl_wit::{
    diagnostics::{DiagnosticsBuilder, Severity},
    ir2wit,
    webidl2ir::{self, Source},
    wit2disk,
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
    /// Print all diagnostics.
    #[arg(short, long)]
    verbose: bool,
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

    // Generate WIT and report errors
    let mut diagnostics = DiagnosticsBuilder::new();
    let defs = webidl2ir::parse(&sources, &mut diagnostics);
    // TODO: Ryan's code has something about DOMException here, why?
    let package = ir2wit::generate(&defs, &args.global, &mut diagnostics);

    let diags = diagnostics.collect();
    for d in diags.iter() {
        if args.verbose || d.severity == Severity::Error {
            eprintln!("{d}")
        }
    }
    if package.is_none() {
        // TODO: Error code
        return Ok(());
    }
    let package = package.unwrap();

    // Emit WIT to disk
    let mut out: Box<dyn Write> = match args.output {
        Some(path) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let f = File::create(path)?;
            Box::new(BufWriter::new(f))
        }
        None => Box::new(io::stdout().lock()),
    };
    wit2disk::emit(&mut out, &package)?;
    out.flush()?;

    Ok(())
}
