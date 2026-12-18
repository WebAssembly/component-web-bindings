pub mod names;

use std::{cell::RefCell, collections::BTreeMap, fmt};

use crate::{
    diagnostics::DiagnosticsBuilder,
    ir::{Defs, Interface, Member, MemberKind, Type},
    ir2wit::names::Case,
    wit,
};

/// Generates a WIT package given a parsed set of WebIDL definitions and the
/// global being targeted, e.g. Window or DedicatedWorkerGlobalScope.
pub fn generate(
    defs: &Defs,
    global: &str,
    diagnostics: &mut DiagnosticsBuilder,
) -> Option<wit::Package> {
    let mut g = Generator::new();
    g.generate(defs, global, diagnostics)
}

struct Generator {
    // Types synthesized while generating (e.g. unions). Keys are WIT names.
    defined_types: RefCell<BTreeMap<String, wit::TypeDef>>,
}

impl Generator {
    pub fn new() -> Generator {
        Generator {
            defined_types: BTreeMap::new().into(),
        }
    }

    pub fn generate(
        &mut self,
        defs: &Defs,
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

        // Find all WebIDL interfaces that are exposed on the current global,
        // and generate resource types for all of them before moving on to
        // their members.
        let mut exposed_interfaces: Vec<(names::Name, &Interface)> = Vec::new();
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

            let wit_name = names::identifier_to_name(interface.name, Case::Pascal);
            self.define_type(
                wit::TypeDef::Resource(wit::Resource {
                    name: wit_name.label.clone(),
                    external_id: wit_name.external_id.clone(),
                    parent: None, // TODO(subtyping)
                    members: Vec::new(),
                    docs: Vec::new(),
                }),
                diagnostics,
            );
            exposed_interfaces.push((wit_name, interface));
        }

        // TODO: Check that we have an `Error` resource type (or don't because we write our own prelude obviously)

        // Process the members of each interface and add their functions to their WIT types.
        for (wit_name, interface) in exposed_interfaces.iter() {
            let wit_resource_funcs = self.members(interface.name, &interface.members, diagnostics);
            let Some(wit::TypeDef::Resource(r)) =
                self.defined_types.get_mut().get_mut(&wit_name.label)
            else {
                unreachable!("{} should be a defined resource type", wit_name.label);
            };
            r.members = wit_resource_funcs;
        }

        // Sort and transfer all defined types to the wasm:js/global interface.
        for (_, td) in self.defined_types.borrow().iter() {
            wit_global_interface.types.push(td.clone());
        }
        wit_global_interface.types.sort_by(|a, b| {
            a.name()
                .to_ascii_lowercase()
                .cmp(&b.name().to_ascii_lowercase())
        });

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
                    let wit_type_result = match self.type_to_wit(ty, Pos::Result, diagnostics) {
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
                        let wit_type_param = match self.type_to_wit(ty, Pos::Param, diagnostics) {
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
                        wit_funcs.push(to_string_func())
                    }
                }
                _ => {} // TODO
            }
        }
        wit_funcs
    }

    fn type_to_wit(
        &self,
        t: &Type,
        pos: Pos,
        diagnostics: &mut DiagnosticsBuilder,
    ) -> Result<wit::Type, Unsupported> {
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
                list_type(self.type_to_wit(t, pos, diagnostics)?)
            }
            Type::AsyncSequence(_) => {
                return Err(Unsupported::Unsupported("async_sequence".into()));
            }
            Type::Record(k, v) => match pos {
                Pos::Param => return Err(Unsupported::UnsupportedAsParam("record<K, V>".into())),
                Pos::Result => wit::Type::Map(
                    Box::new(self.type_to_wit(k, pos, diagnostics)?),
                    Box::new(self.type_to_wit(v, pos, diagnostics)?),
                ),
            },
            Type::Promise(_) => return Err(Unsupported::Unsupported("Promise".into())),
            Type::Union(types) => self.inline_union_type(types, pos, diagnostics)?,
            Type::Nullable(t) => option_type(self.type_to_wit(t, pos, diagnostics)?),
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

        // If the name has already been defined, we can use it, but if it's a
        // resource type in param position we need to use `borrow`.
        let wit_name = names::identifier_to_label(ident);
        match self.defined_types.borrow().get(&wit_name) {
            Some(wit::TypeDef::Resource(_)) if pos == Pos::Param => {
                return Ok(wit::Type::Borrow(wit_name));
            }
            Some(_) => return Ok(wit::Type::Defined(wit_name)),
            None => {}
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

    // Inline unions need to synthesize a WIT union type definition and then
    // refer to it by name.
    fn inline_union_type(
        &self,
        types: &Vec<Type>,
        pos: Pos,
        diagnostics: &mut DiagnosticsBuilder,
    ) -> Result<wit::Type, Unsupported> {
        // Flatten WebIDL types to a single list and extract nullability.
        let (flattened_types, nullable) = self.flatten_union(types);

        // Convert flattened WebIDL types to WIT types and deduplicate them.
        let mut unique_wit_types: Vec<wit::Type> = Vec::new();
        let mut has_resource = false;
        for ft in flattened_types.iter() {
            let wit_type = self.type_to_wit(*ft, pos, diagnostics)?;
            if self.has_resource(&wit_type) {
                has_resource = true;
            }
            if !unique_wit_types.contains(&wit_type) {
                unique_wit_types.push(wit_type);
            }
        }
        assert!(unique_wit_types.len() > 0);

        // If we ended up with only a single WIT type, just use that instead of
        // generating a union with one case. (Handles `DOMString or USVString`
        // for example.)
        if unique_wit_types.len() == 1 {
            return Ok(unique_wit_types[0].clone());
        }

        // TODO: Check distinguishable kinds and reject unions that don't work

        // Build the union type and register it. Because resource types need to
        // be `borrow` in param position and `own` in result position, we
        // unfortunately need to generate distinct unions for each case
        // whenever resource types are involved.
        let case_names: Vec<String> = unique_wit_types
            .iter()
            .map(|t| union_case_label(t))
            .collect();
        let cases: Vec<wit::UnionCase> = unique_wit_types
            .iter()
            .zip(case_names.iter())
            .map(|(ty, name)| wit::UnionCase {
                name: name.clone(),
                ty: ty.clone(),
                docs: "".into(),
            })
            .collect();
        let mut union_name = case_names.join("-or-");
        if pos == Pos::Result && has_resource {
            union_name.push_str("-result");
        }
        self.define_type(
            wit::TypeDef::Union {
                name: union_name.clone(),
                cases: cases,
                docs: "".into(),
            },
            diagnostics,
        );

        let union_type = wit::Type::Defined(union_name);
        Ok(match nullable {
            true => option_type(union_type),
            false => union_type,
        })
    }

    /// Save a new type definition, or emit an error if the name conflicts with
    /// an existing type.
    fn define_type(&self, def: wit::TypeDef, diagnostics: &mut DiagnosticsBuilder) {
        let mut defined_types = self.defined_types.borrow_mut();
        match defined_types.get(def.name()) {
            Some(existing) => {
                if *existing != def {
                    diagnostics.error(
                        "type-conflict",
                        def.name(),
                        "two different types were generated with this name",
                    );
                }
            }
            None => {
                defined_types.insert(def.name().clone(), def);
            }
        }
    }

    /// Checks whether a WIT type contains a resource type (deeply).
    /// TODO: Change the Type representation to have a `contains_resource` flag
    /// that we set as we build types.
    fn has_resource(&self, t: &wit::Type) -> bool {
        match t {
            wit::Type::Bool
            | wit::Type::S8
            | wit::Type::U8
            | wit::Type::S16
            | wit::Type::U16
            | wit::Type::S32
            | wit::Type::U32
            | wit::Type::S64
            | wit::Type::U64
            | wit::Type::F32
            | wit::Type::F64
            | wit::Type::String => false,
            wit::Type::List(t) | wit::Type::Option(t) => self.has_resource(t),
            wit::Type::Result(ok, err) => {
                ok.as_ref().is_some_and(|t| self.has_resource(t))
                    || err.as_ref().is_some_and(|t| self.has_resource(t))
            }
            wit::Type::Map(k, v) => self.has_resource(k) || self.has_resource(v),
            wit::Type::Borrow(_) => true,
            wit::Type::Defined(n) => match self.defined_types.borrow().get(n) {
                Some(td) => match td {
                    wit::TypeDef::Resource(_) => true,
                    wit::TypeDef::Record { fields, .. } => {
                        fields.iter().any(|(_, ty)| self.has_resource(ty))
                    }
                    wit::TypeDef::Enum { .. } => false,
                    wit::TypeDef::Alias { ty, .. } => self.has_resource(ty),
                    wit::TypeDef::Union { cases, .. } => {
                        cases.iter().any(|c| self.has_resource(&c.ty))
                    }
                },
                None => unreachable!("we should never encounter an unknown defined type"),
            },
        }
    }

    // TODO: I think this is wrong because it doesn't flatten the contents of nullables,
    // and probably that kind of thing pushes it to be a more general thing like in the
    // vibecoded version.
    fn flatten_union<'a>(&self, types: &'a Vec<Type>) -> (Vec<&Type<'a>>, bool) {
        let mut members: Vec<&Type> = Vec::new();
        let mut nullable = false;
        fn flatten_rec<'a>(
            types: &'a Vec<Type>,
            members: &mut Vec<&'a Type<'a>>,
            nullable: &mut bool,
        ) {
            for t in types.iter() {
                match t {
                    Type::Nullable(t) => {
                        members.push(t.as_ref());
                        *nullable = true;
                    }
                    Type::Union(types) => {
                        flatten_rec(types, members, nullable);
                    }
                    _ => {
                        members.push(t);
                    }
                }
            }
        }
        flatten_rec(types, &mut members, &mut nullable);
        (members, nullable)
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

fn to_string_func() -> wit::Func {
    wit::Func {
        name: "to-string".into(),
        external_id: None,
        annotations: wit::FuncAnnotations::method(),
        params: Vec::new(),
        result: Some(wit::Type::String),
        docs: "".into(), // TODO(docs)
    }
}

/// Derives a WIT name from a WIT type for the members of a WebIDL union.
fn union_case_label(t: &wit::Type) -> String {
    match t {
        wit::Type::Bool => "bool".into(),
        wit::Type::S8 => "s8".into(),
        wit::Type::U8 => "u8".into(),
        wit::Type::S16 => "s16".into(),
        wit::Type::U16 => "u16".into(),
        wit::Type::S32 => "s32".into(),
        wit::Type::U32 => "u32".into(),
        wit::Type::S64 => "s64".into(),
        wit::Type::U64 => "u64".into(),
        wit::Type::F32 => "f32".into(),
        wit::Type::F64 => "f64".into(),
        wit::Type::String => "string".into(),
        wit::Type::List(t) => format!("{}-list", union_case_label(t)),
        wit::Type::Map(k, v) => format!("{}-{}-map", union_case_label(k), union_case_label(v)),
        wit::Type::Defined(n) | wit::Type::Borrow(n) => names::identifier_to_label(n),
        wit::Type::Option(_) | wit::Type::Result(..) => unreachable!(),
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
