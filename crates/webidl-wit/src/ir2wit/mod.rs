pub mod names;

use std::{collections::HashSet, fmt};

use crate::{
    diagnostics::DiagnosticsBuilder,
    ir::{Defs, MemberKind, Type},
    ir2wit::names::Case,
    wit,
};

pub fn generate(
    defs: &Defs,
    global: &str,
    diagnostics: &mut DiagnosticsBuilder,
) -> Option<wit::Package> {
    let mut g = Generator::new();
    g.generate(defs, global, diagnostics)
}

struct Generator<'a> {
    exposed_interfaces: HashSet<&'a str>,
}

impl<'a> Generator<'a> {
    pub fn new() -> Generator<'a> {
        Generator {
            exposed_interfaces: HashSet::new(),
        }
    }

    pub fn generate(
        &mut self,
        defs: &Defs<'a>,
        global: &str,
        diagnostics: &mut DiagnosticsBuilder,
    ) -> Option<wit::Package> {
        let mut wit_global_interface = wit::Interface {
            name: "global".into(),
            ..Default::default()
        };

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

        // TODO: comment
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

            // TODO: Name conflicts? in the end we'll have to exclude one or the other but maybe we just manually exclude things. If it's even a problem.
            self.exposed_interfaces.insert(interface.name);
        }

        // TODO: Check that we have an `Error` resource type

        // Each exposed WebIDL interface becomes a component model resource type.
        for interface_name in self.exposed_interfaces.iter() {
            let interface = &defs.interfaces[interface_name];
            let mut wit_funcs: Vec<wit::Func> = Vec::new();
            for member in interface.members.iter() {
                match &member.kind {
                    // Attributes map to component getters (and setters, depending on readonly).
                    MemberKind::Attribute {
                        name,
                        ty,
                        readonly,
                        is_static,
                        stringifier,
                    } => {
                        let wit_name = names::identifier_to_name(*name, Case::Camel);
                        let wit_type = match self.type_to_wit(ty, Pos::Result) {
                            Ok(t) => t,
                            Err(e) => {
                                diagnostics.dropped(
                                    e.kind(),
                                    format!("{}.{}", interface_name, name),
                                    e.to_string(),
                                );
                                continue;
                            }
                        };
                        wit_funcs.push(wit::Func {
                            name: wit_name.label.clone(),
                            external_id: wit_name.external_id.clone(),
                            annotations: wit::FuncAnnotations::getter(*is_static),
                            params: Vec::new(),
                            result: Some(wit_type.clone()),
                            docs: "".into(), // TODO(docs)
                        });
                        if !readonly {
                            wit_funcs.push(wit::Func {
                                name: wit_name.label,
                                external_id: wit_name.external_id,
                                annotations: wit::FuncAnnotations::setter(*is_static),
                                params: vec![("value".into(), wit_type)],
                                result: Some(wit::Type::Result(None, self.error_type())),
                                docs: "".into(), // TODO(docs)
                            })
                        }
                    }
                    _ => todo!(),
                }
            }
            wit_global_interface
                .types
                .push(wit::TypeDef::Resource(wit::Resource {
                    name: interface.name.into(),
                    external_id: todo!(),
                    parent: todo!(),
                    members: todo!(),
                    docs: todo!(),
                }));
        }

        Some(wit::Package {
            name: "wasm:js".into(),
            interfaces: vec![],
        })
    }

    fn type_to_wit(&self, t: &Type, pos: Pos) -> Result<wit::Type, Unsupported> {
        self.type_to_wit_rec(t, pos)
    }

    fn type_to_wit_rec(&self, t: &Type, pos: Pos) -> Result<wit::Type, Unsupported> {
        Ok(match t {
            Type::Any => todo!(),
            Type::Undefined => return Err(Unsupported::Undefined),
            Type::Boolean => wit::Type::Bool,
            Type::Byte => wit::Type::S8,
            Type::Octet => wit::Type::U8,
            Type::Short => wit::Type::S16,
            Type::UnsignedShort => wit::Type::U16,
            Type::Long => wit::Type::S32,
            Type::UnsignedLong => wit::Type::U32,
            Type::LongLong | Type::UnsignedLongLong => wit::Type::F64,
            Type::Float => wit::Type::F32,
            Type::Double => wit::Type::F64,
            Type::BigInt => wit::Type::S64,
            Type::DOMString | Type::USVString | Type::ByteString => wit::Type::String,
            Type::Object => todo!(),
            Type::Symbol => todo!(),
            Type::Sequence(_) => todo!(),
            Type::FrozenArray(_) => todo!(),
            Type::ObservableArray(_) => todo!(),
            Type::AsyncSequence(_) => todo!(),
            Type::Record(_, _) => todo!(),
            Type::Promise(_) => todo!(),
            Type::Union(_) => todo!(),
            Type::Nullable(_) => todo!(),
            Type::Named(n) => self.named_type(n, pos)?,
        })
    }

    fn named_type(&self, ident: &str, pos: Pos) -> Result<wit::Type, Unsupported> {
        match ident {
            // Typed arrays map to component numeric lists
            "Int8Array" => return Ok(list_type(wit::Type::S8)),
            "Int16Array" => return Ok(list_type(wit::Type::S16)),
            "Uint16Array" => return Ok(list_type(wit::Type::U16)),
            "Int32Array" => return Ok(list_type(wit::Type::S32)),
            "Uint32Array" => return Ok(list_type(wit::Type::U32)),
            "Float32Array" => return Ok(list_type(wit::Type::F32)),
            "Float64Array" => return Ok(list_type(wit::Type::F64)),
            "BigInt64Array" => return Ok(list_type(wit::Type::S64)),
            "BigUint64Array" => return Ok(list_type(wit::Type::U64)),

            // These three are typedefs that encompass a buffer-y thing, all
            // of which work fine in param position (as they can be converted
            // to a Uint8Array) but not in result position without doing some
            // kind of obnoxious union of resource types, which probably
            // wouldn't round-trip the way we want?
            //
            // TODO: See if these are actually returned and see if we need to
            // improve the ergonomics of those APIs.
            "BufferSource" | "ArrayBufferView" | "AllowSharedBufferSource" => match pos {
                Pos::Param => return Ok(list_type(wit::Type::U8)),
                Pos::Result => return Err(Unsupported::BufferResult(ident.into())),
            },
        }
    }

    fn error_type(&self) -> Option<Box<wit::Type>> {
        Some(Box::new(wit::Type::Defined("error".into())))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pos {
    Param,
    Result,
}

fn list_type(elem: wit::Type) -> wit::Type {
    wit::Type::List(Box::new(elem))
}

#[derive(Clone, Debug)]
enum Unsupported {
    // Undefined alone has no representation in the component model.
    Undefined,
    // Buffer-y typedefs like BufferSource cannot be sensibly returned to JS (yet?).
    BufferResult(String),
}

impl Unsupported {
    fn kind(&self) -> &'static str {
        match self {
            Unsupported::Undefined => "undefined",
            Unsupported::BufferResult(_) => "buffer",
        }
    }
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unsupported::Undefined => write!(f, "`undefined` is not supported on its own"),
            Unsupported::BufferResult(n) => {
                write!(f, "`{n}` must be returned as a resource type")
            }
        }
    }
}
