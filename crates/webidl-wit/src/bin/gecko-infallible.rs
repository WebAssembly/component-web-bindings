//! Produces `crates/webidl-wit/src/INFALLIBLE_APIS.json` from Gecko's WebIDL
//! (as vendored by `vendor_gecko.sh`). Gecko marks members that can throw with `[Throws]`,
//! `[GetterThrows]`, or `[SetterThrows]`; everything else cannot throw (aside
//! from argument conversion, which we don't care about).

use std::{
    collections::BTreeSet,
    fs::File,
    io::{BufWriter, Write},
    path::PathBuf,
};

use anyhow::Result;
use clap::Parser;
use webidl_wit::{
    diagnostics::{DiagnosticsBuilder, Severity},
    infallible::{Entry, Infallible, Source},
    ir::{Member, MemberKind},
    webidl2ir,
};

const GECKO_REPO: &str = "mozilla-firefox/firefox";

#[derive(Parser)]
struct Args {
    /// Directory of Gecko `.webidl` files, containing a `REVISION` file.
    input: PathBuf,
    /// Path to write the JSON to.
    #[arg(short, long)]
    output: PathBuf,
    /// Print all diagnostics.
    #[arg(short, long)]
    verbose: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();

    let rev = std::fs::read_to_string(args.input.join("REVISION"))?
        .trim()
        .to_string();

    let mut paths = Vec::new();
    for entry in std::fs::read_dir(&args.input)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "webidl") {
            paths.push(path);
        }
    }
    paths.sort();

    let mut sources = Vec::new();
    for p in paths {
        let text = std::fs::read_to_string(&p)?;
        sources.push(webidl2ir::Source {
            name: p.display().to_string(),
            text: preprocess(&text),
        });
    }

    let mut diagnostics = DiagnosticsBuilder::new();
    let defs = webidl2ir::parse(&sources, &mut diagnostics);
    for d in diagnostics.collect() {
        if args.verbose || d.severity == Severity::Error {
            eprintln!("{d}");
        }
    }

    let mut out = Infallible {
        source: Source {
            repo: GECKO_REPO.into(),
            rev,
        },
        ..Default::default()
    };
    for interface in defs.interfaces.values() {
        if interface.ext.has("ChromeOnly") {
            continue;
        }
        let entry = entry(&interface.members);
        if !entry.is_empty() {
            out.owners.insert(interface.name.to_string(), entry);
        }
    }
    for namespace in defs.namespaces.values() {
        if namespace.ext.has("ChromeOnly") {
            continue;
        }
        let entry = entry(&namespace.members);
        if !entry.is_empty() {
            let prev = out.owners.insert(namespace.name.to_string(), entry);
            assert!(prev.is_none(), "{} is both an interface and a namespace", namespace.name);
        }
    }

    let mut w = BufWriter::new(File::create(&args.output)?);
    serde_json::to_writer_pretty(&mut w, &out)?;
    writeln!(w)?;
    w.flush()?;
    Ok(())
}

/// Blanks out lines of Gecko WebIDL that aren't standard WebIDL:
///
/// - Preprocessor lines (`#ifdef` etc.). This keeps all branches; Gecko's
///   WebIDL has no `#else`, so this never produces conflicting definitions.
/// - Forward declarations like `interface URI;`.
fn preprocess(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let is_forward_decl = line
            .strip_prefix("interface ")
            .and_then(|rest| rest.trim_end().strip_suffix(';'))
            .is_some_and(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        if !line.starts_with('#') && !is_forward_decl {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// Computes the infallible members of an interface or namespace. Overloads are
/// infallible only if every overload is infallible.
fn entry(members: &[Member]) -> Entry {
    let mut ops: BTreeSet<String> = BTreeSet::new();
    let mut throwing_ops: BTreeSet<String> = BTreeSet::new();
    let mut getters: BTreeSet<String> = BTreeSet::new();
    let mut setters: BTreeSet<String> = BTreeSet::new();
    let mut has_constructor = false;
    let mut constructor_throws = false;

    for m in members {
        if m.ext.has("ChromeOnly") {
            continue;
        }
        let throws = m.ext.has("Throws");
        match &m.kind {
            MemberKind::Operation {
                name: Some(name), ..
            } => {
                ops.insert(name.to_string());
                if throws {
                    throwing_ops.insert(name.to_string());
                }
            }
            MemberKind::Attribute { name, readonly, .. } => {
                if !throws && !m.ext.has("GetterThrows") {
                    getters.insert(name.to_string());
                }
                if !readonly && !throws && !m.ext.has("SetterThrows") {
                    setters.insert(name.to_string());
                }
            }
            MemberKind::Constructor { .. } => {
                has_constructor = true;
                constructor_throws |= throws;
            }
            _ => {}
        }
    }

    Entry {
        constructor: has_constructor && !constructor_throws,
        operations: ops.difference(&throwing_ops).cloned().collect(),
        getters,
        setters,
    }
}
