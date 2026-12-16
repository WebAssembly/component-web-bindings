pub mod names;

use std::{collections::BTreeSet, fmt};

use crate::{
    diagnostics::DiagnosticsBuilder,
    ir::{Defs, Member, MemberKind, Type},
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
    exposed_interfaces: BTreeSet<&'a str>,
}

impl<'a> Generator<'a> {
    pub fn new() -> Generator<'a> {
        Generator {
            exposed_interfaces: BTreeSet::new(),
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

        // TODO: Check that we have an `Error` resource type (or don't because we write our own prelude obviously)

        // Each exposed WebIDL interface becomes a component model resource type.
        for interface_name in self.exposed_interfaces.iter() {
            let interface = &defs.interfaces[interface_name];
            let wit_name = names::identifier_to_name(interface.name, Case::Pascal);
            let wit_resource_funcs = self.members(interface.name, &interface.members, diagnostics);
            wit_global_interface
                .types
                .push(wit::TypeDef::Resource(wit::Resource {
                    name: wit_name.label,
                    external_id: wit_name.external_id,
                    parent: None, // TODO(subtyping)
                    members: wit_resource_funcs,
                    docs: Vec::new(),
                }));
        }

        let mut final_interfaces: Vec<wit::Interface> = Vec::new();
        final_interfaces.push(wit_global_interface);

        Some(wit::Package {
            name: "wasm:js".into(),
            interfaces: final_interfaces,
        })
    }

    // Return the WIT functions for a given interface or namespace.
    fn members(
        &self,
        owner: &str,
        members: &[Member],
        diagnostics: &mut DiagnosticsBuilder,
    ) -> Vec<wit::Func> {
        let mut wit_funcs: Vec<wit::Func> = Vec::new();
        for m in members.iter() {
            let item = format!("{}.{}", owner, m.name().unwrap_or("constructor"));
            if m.ext.has("LegacyUnforgeable") {
                diagnostics.warning(
                    "unforgeable",
                    &item,
                    "[LegacyUnforgeable] members aren't on the prototype",
                );
            }
            match &m.kind {
                // Attributes map to component getters (and setters, depending on readonly).
                MemberKind::Attribute {
                    name,
                    ty,
                    readonly,
                    is_static,
                    stringifier,
                } => {
                    let wit_name = names::identifier_to_name(*name, Case::Camel);
                    let wit_type_result = match self.type_to_wit(ty, Pos::Result) {
                        Ok(t) => t,
                        Err(e) => {
                            diagnostics.dropped(e.kind(), item, e.to_string());
                            continue;
                        }
                    };
                    wit_funcs.push(wit::Func {
                        name: wit_name.label.clone(),
                        external_id: wit_name.external_id.clone(),
                        annotations: wit::FuncAnnotations::getter(*is_static),
                        params: Vec::new(),
                        result: Some(wit_type_result.clone()),
                        docs: "".into(), // TODO(docs)
                    });
                    if !readonly {
                        let wit_type_param = match self.type_to_wit(ty, Pos::Param) {
                            Ok(t) => t,
                            Err(e) => {
                                diagnostics.dropped(e.kind(), item, e.to_string());
                                continue;
                            }
                        };
                        wit_funcs.push(wit::Func {
                            name: wit_name.label,
                            external_id: wit_name.external_id,
                            annotations: wit::FuncAnnotations::setter(*is_static),
                            params: vec![("value".into(), wit_type_param)],
                            result: Some(wit::Type::Result(None, self.error_type())),
                            docs: "".into(), // TODO(docs)
                        })
                    }

                    // If `stringifier` is present, then this attribute
                    // will be used for the toString value, which we don't
                    // really care about except to generate a to-string
                    // method.
                    if *stringifier {
                        wit_funcs.push(to_string())
                    }
                }
                _ => {} // TODO
            }
        }
        wit_funcs
    }

    fn type_to_wit(&self, t: &Type, pos: Pos) -> Result<wit::Type, Unsupported> {
        Ok(match t {
            Type::Any => return self.js_value_type(pos),
            Type::Undefined => return Err(Unsupported::Unsupported("undefined".into())),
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
            Type::Object => return self.object_type(pos),
            Type::Symbol => return Err(Unsupported::Unknown("Symbol".into())),
            Type::Sequence(t) | Type::FrozenArray(t) | Type::ObservableArray(t) => {
                list_type(self.type_to_wit(t, pos)?)
            }
            Type::AsyncSequence(_) => {
                return Err(Unsupported::Unsupported("async_sequence".into()));
            }
            Type::Record(k, v) => match pos {
                Pos::Param => return Err(Unsupported::UnsupportedAsParam("record<K, V>".into())),
                Pos::Result => wit::Type::Map(
                    Box::new(self.type_to_wit(k, pos)?),
                    Box::new(self.type_to_wit(v, pos)?),
                ),
            },
            Type::Promise(_) => return Err(Unsupported::Unsupported("Promise".into())),
            Type::Union(types) => self.inline_union_type(types, pos)?,
            Type::Nullable(t) => option_type(self.type_to_wit(t, pos)?),
            Type::Named(n) => self.named_type(n, pos)?,
        })
    }

    fn named_type(&self, ident: &str, pos: Pos) -> Result<wit::Type, Unsupported> {
        // Early-out with several well-known named WebIDL types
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
                Pos::Result => return Err(Unsupported::UnsupportedAsResult(ident.into())),
            },

            // It's not possible to satisfy a lowered Uint8ClampedArray param
            // because no component type maps to it, but a Uint8ClampedArray
            // result maps to list<u8> just fine. Ditto for Float16Array with
            // list<f32>.
            "Uint8ClampedArray" => match pos {
                Pos::Param => return Err(Unsupported::UnsupportedAsParam(ident.into())),
                Pos::Result => return Ok(list_type(wit::Type::U8)),
            },
            "Float16Array" => match pos {
                Pos::Param => return Err(Unsupported::UnsupportedAsParam(ident.into())),
                Pos::Result => return Ok(list_type(wit::Type::F32)),
            },

            "WindowProxy" => return self.named_type("Window", pos),

            _ => {}
        }

        // Names that correspond to WebIDL interfaces are mapped to WIT as
        // resource types, which are represented in params as borrow<foo>.
        if let Some(r) = self.exposed_interfaces.get(ident) {
            return Ok(match pos {
                Pos::Param => wit::Type::Borrow((*r).into()),
                Pos::Result => wit::Type::Defined((*r).into()),
            });
        }

        Err(Unsupported::Unknown(ident.into()))
    }

    fn js_value_type(&self, pos: Pos) -> Result<wit::Type, Unsupported> {
        self.named_type("js-value", pos)
    }

    fn object_type(&self, pos: Pos) -> Result<wit::Type, Unsupported> {
        self.named_type("object", pos)
    }

    fn error_type(&self) -> Option<Box<wit::Type>> {
        Some(Box::new(wit::Type::Defined("error".into())))
    }

    fn inline_union_type(&self, types: &Vec<Type>, pos: Pos) -> Result<wit::Type, Unsupported> {
        // TODO: Produce and register a wit::TypeDef::Union
        Ok(wit::Type::Defined("some union idk".into()))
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

fn option_type(inner: wit::Type) -> wit::Type {
    wit::Type::Option(Box::new(inner))
}

fn to_string() -> wit::Func {
    wit::Func {
        name: "to-string".into(),
        external_id: None,
        annotations: wit::FuncAnnotations::method(),
        params: Vec::new(),
        result: Some(wit::Type::String),
        docs: "".into(), // TODO(docs)
    }
}

#[derive(Clone, Debug)]
enum Unsupported {
    // Unknown type name.
    Unknown(String),
    // Type is recognized but not yet supported.
    Unsupported(String),
    UnsupportedAsParam(String),
    UnsupportedAsResult(String),
}

impl Unsupported {
    fn kind(&self) -> &'static str {
        match self {
            Unsupported::Unknown(_) => "unknown",
            Unsupported::Unsupported(_) => "unsupported",
            Unsupported::UnsupportedAsParam(_) => "unsupported-param",
            Unsupported::UnsupportedAsResult(_) => "unsupported-result",
        }
    }
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unsupported::Unknown(n) => write!(f, "unknown type `{n}`"),
            Unsupported::Unsupported(n) => write!(f, "type `{n}` is not supported yet"),
            Unsupported::UnsupportedAsParam(n) => {
                write!(f, "`{n}` is not supported as a param")
            }
            Unsupported::UnsupportedAsResult(n) => {
                write!(f, "`{n}` is not supported as a result")
            }
        }
    }
}
