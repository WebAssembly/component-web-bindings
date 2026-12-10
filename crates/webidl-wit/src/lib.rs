pub mod diagnostics;
pub mod ir;
pub mod parse;
pub mod wit;

use diagnostics::{Diagnostic, DiagnosticsBuilder};
use wit::Package;

pub struct Source {
    pub name: String,
    pub text: String,
}

pub struct Output {
    pub package: Option<wit::Package>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn generate(sources: &[Source], global: &str) -> Output {
    let mut diagnostics = DiagnosticsBuilder::new();
    let mut defs = parse::parse(sources, &mut diagnostics);

    // TODO: Ryan's code has some weird DOMException thing here, why?

    // TODO
    let package = Package {
        name: "test".into(),
        interfaces: vec![],
    };
    Output {
        package: Some(package),
        diagnostics: diagnostics.collect(),
    }
}
