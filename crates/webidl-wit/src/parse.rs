use std::collections::BTreeMap;

use crate::diagnostics::DiagnosticsBuilder;
use crate::ir::*;

pub struct Source {
    pub name: String,
    pub text: String,
}

pub fn webidl2ir<'src>(
    sources: &'src [Source],
    diagnostics: &mut DiagnosticsBuilder,
) -> Defs<'src> {
    let mut b = Builder::default();
    // for source in sources {

    // }
}

#[derive(Default)]
struct Builder<'src> {
    defs: Defs<'src>,
    partial_interfaces: Vec<(String, Vec<Member<'src>>)>,
    partial_namespaces: Vec<(String, Vec<Member<'src>>)>,
    partial_dictionaries: Vec<(String, Vec<DictionaryMember<'src>>)>,
    mixins: BTreeMap<String, Vec<Member<'src>>>,
    partial_mixins: Vec<(String, Vec<Member<'src>>)>,
    includes: Vec<(String, String)>,
}
