use crate::{ir::Defs, wit};

pub fn generate(defs: &Defs) -> wit::Package {
    wit::Package {
        name: "wasm:js".into(),
        interfaces: vec![],
    }
}
