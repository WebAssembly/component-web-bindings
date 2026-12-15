use crate::{diagnostics::DiagnosticsBuilder, ir::Defs, wit};

pub fn generate(
    defs: &Defs,
    global: &str,
    diagnostics: &mut DiagnosticsBuilder,
) -> Option<wit::Package> {
    // global_names is the value of the [Global] extended attribute for the
    // interface named `global`. For example, the Window interface has
    // [Global=Window] and the DedicatedWorkerGlobalScope interface has
    // [Global=(Worker,DedicatedWorker)].
    let Some(global_interface) = defs.interfaces.get(global) else {
        diagnostics.error(
            "unknown-global",
            global,
            format!("no interface found named {}", global),
        );
        return None;
    };
    let Some(global_names) = global_interface.ext.list("Global") else {
        diagnostics.error(
            "unknown-global",
            global,
            format!("{} interface has no [Global] attribute", global),
        );
        return None;
    };

    for (name, interface) in &defs.interfaces {
        // Skip interfaces that are not exposed or not supported
        if !interface.exposed(&global_names) {
            continue;
        }
        if interface.ext.has("LegacyNoInterfaceObject") {
            diagnostics.dropped(
                "no-interface-object",
                *name,
                "[LegacyNoInterfaceObject] is not supported",
            );
            continue;
        }
        if interface.ext.has("LegacyNamespace") {
            diagnostics.dropped(
                "legacy-namespace",
                *name,
                "[LegacyNamespace] interfaces are not supported",
            );
            continue;
        }
        if interface.ext.has("LegacyFactoryFunction") {
            diagnostics.dropped(
                "legacy-factory-function",
                *name,
                "[LegacyFactoryFunction] is not supported",
            );
            continue;
        }
    }

    Some(wit::Package {
        name: "wasm:js".into(),
        interfaces: vec![],
    })
}
