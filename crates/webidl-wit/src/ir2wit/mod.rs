pub mod names;

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fmt,
};

use crate::{
    diagnostics::DiagnosticsBuilder,
    ir::{Argument, Defs, Exposure, Interface, Member, MemberKind, Type},
    ir2wit::names::Case,
    wit,
};

/// Some WebIDL typedefs have well-known mappings in our bindings. For example,
/// `BufferSource` maps to `list<u8>` when used as a param. Such typedefs must
/// be excluded from certain parts of the generation process.
const WELL_KNOWN_TYPEDEFS: &[&str] =
    &["BufferSource", "ArrayBufferView", "AllowSharedBufferSource"];

/// Generates a WIT package given a parsed set of WebIDL definitions and the
/// global being targeted, e.g. Window or DedicatedWorkerGlobalScope.
pub fn generate(
    defs: &Defs,
    global: &str,
    diagnostics: &mut DiagnosticsBuilder,
) -> Option<wit::Package> {
    let mut g = Generator::new(defs, diagnostics);
    g.generate(global)
}

struct Generator<'a> {
    defs: &'a Defs<'a>,
    /// Types synthesized while generating (e.g. unions). Keys are WIT names,
    /// values are the the typedef and a bool for whether the typedef contains
    /// a resource type.
    defined_types: RefCell<BTreeMap<String, (wit::TypeDef, /* has_resource */ bool)>>,
    diagnostics: RefCell<&'a mut DiagnosticsBuilder>,
}

impl<'a> Generator<'a> {
    pub fn new(defs: &'a Defs<'a>, diagnostics: &'a mut DiagnosticsBuilder) -> Generator<'a> {
        Generator {
            defs,
            defined_types: BTreeMap::new().into(),
            diagnostics: diagnostics.into(),
        }
    }

    pub fn generate(&mut self, global: &str) -> Option<wit::Package> {
        let defs = self.defs;
        let mut wit_global_interface = wit::Interface {
            name: "global".into(),
            ..Default::default()
        };

        // global_names is the value of the [Global] extended attribute for the
        // interface named `global`. For example, the Window interface has
        // [Global=Window] and the DedicatedWorkerGlobalScope interface has
        // [Global=(Worker,DedicatedWorker)].
        let Some(global_interface) = defs.interfaces.get(global) else {
            self.diagnostics.borrow_mut().error(
                "unknown-global",
                global,
                format!("no interface found named {}", global),
            );
            return None;
        };
        let Some(global_names) = global_interface.ext.list("Global") else {
            self.diagnostics.borrow_mut().error(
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
                self.diagnostics.borrow_mut().dropped(
                    "no-interface-object",
                    *name,
                    "[LegacyNoInterfaceObject] is not supported",
                );
                continue;
            }
            if interface.ext.has("LegacyNamespace") {
                self.diagnostics.borrow_mut().dropped(
                    "legacy-namespace",
                    *name,
                    "[LegacyNamespace] interfaces are not supported",
                );
                continue;
            }
            if interface.ext.has("LegacyFactoryFunction") {
                self.diagnostics.borrow_mut().dropped(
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
                /*has_resource*/ true,
            );
            exposed_interfaces.push((wit_name, interface));
        }

        // TODO: Check that we have an `Error` resource type (or don't because we write our own prelude obviously)

        // Process the members of each interface and add their functions to their WIT types.
        for (wit_name, interface) in exposed_interfaces.iter() {
            // Some members are not exposed on the current global; filter them out first.
            let exposed_members: Vec<&Member> = interface
                .members
                .iter()
                .filter(|m| m.exposure == Exposure::None || m.exposure.exposed(&global_names))
                .collect();

            let wit_resource_funcs = self.members(interface.name, &exposed_members);
            let Some((wit::TypeDef::Resource(r), _)) =
                self.defined_types.get_mut().get_mut(&wit_name.label)
            else {
                unreachable!("{} should be a defined resource type", wit_name.label);
            };
            r.members = wit_resource_funcs;
        }

        // Sort and transfer all defined types to the wasm:js/global interface.
        for (td, _) in self.defined_types.borrow().values() {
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
    fn members(&self, owner: &str, members: &[&Member]) -> Vec<wit::Func> {
        // Count overloaded operations up front so we can more efficiently
        // handle overloads below.
        let mut operation_counts: HashMap<&str, usize> = HashMap::new();
        let mut constructor_count = 0;
        for m in members.iter() {
            match &m.kind {
                MemberKind::Operation {
                    name: Some(name), ..
                } => {
                    *operation_counts.entry(name).or_insert(0) += 1;
                }
                MemberKind::Constructor { .. } => constructor_count += 1,
                _ => {}
            }
        }

        // Convert all members to WIT definitions.
        let mut wit_funcs: Vec<wit::Func> = Vec::new();
        for m in members.iter() {
            let item = format!("{}.{}", owner, m.name().unwrap_or("constructor"));

            // TODO: Should we just drop these things...?
            if m.ext.has("LegacyUnforgeable") {
                self.diagnostics.borrow_mut().warning(
                    "unforgeable",
                    &item,
                    "[LegacyUnforgeable] members aren't on the prototype",
                );
            }

            match &m.kind {
                // Constants map to static getters. In principle, bindings can
                // ignore the WIT definition if they have their own definition
                // for the constant.
                MemberKind::Const { name, ty, value: _ } => {
                    let wit_name = names::identifier_to_name(*name, Case::Camel);
                    let wit_type = match self.type_to_wit(ty, Pos::Result) {
                        Ok(t) => t,
                        Err(e) => {
                            self.diagnostics
                                .borrow_mut()
                                .dropped(e.kind(), item, e.to_string());
                            continue;
                        }
                    };
                    wit_funcs.push(wit::Func {
                        name: wit_name.label,
                        external_id: wit_name.external_id,
                        annotations: wit::FuncAnnotations::getter(true),
                        params: Vec::new(),
                        result: Some(wit_type),
                        docs: "".into(), // TODO(docs)
                    });
                }

                // Attributes map to component getters (and setters, depending
                // on readonly).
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
                            self.diagnostics
                                .borrow_mut()
                                .dropped(e.kind(), item, e.to_string());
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
                                self.diagnostics.borrow_mut().dropped(
                                    e.kind(),
                                    item,
                                    e.to_string(),
                                );
                                continue;
                            }
                        };
                        wit_funcs.push(wit::Func {
                            name: wit_name.label,
                            external_id: wit_name.external_id,
                            annotations: wit::FuncAnnotations::setter(*is_static),
                            params: vec![("value".into(), wit_type_param)],
                            result: Some(self.result_type(None, Some(self.error_type()))),
                            docs: "".into(), // TODO(docs)
                        })
                    }

                    // If `stringifier` is present, then this attribute
                    // will be used for the toString value, which we don't
                    // really care about except to generate a to-string
                    // method.
                    if *stringifier {
                        wit_funcs.push(self.to_string_func())
                    }
                }

                // Operations map to normal component functions / methods.
                MemberKind::Operation {
                    name,
                    args,
                    ret,
                    is_static,
                    special,
                    stringifier,
                } => {
                    if *stringifier {
                        wit_funcs.push(self.to_string_func())
                    }

                    // All operations require a name except stringifiers and
                    // special operations. Stringifiers are always fine (since
                    // they always map to `to-string`) but anonymous special
                    // operations are not.
                    let Some(name) = name else {
                        if special.is_some() {
                            // e.g. `getter double (DOMString propertyName);`
                            self.diagnostics.borrow_mut().dropped(
                                "special-operation",
                                format!("{}.<anonymous>", owner),
                                "unnamed special operations are not supported",
                            );
                        }
                        continue;
                    };

                    if operation_counts[name] > 1 {
                        self.diagnostics.borrow_mut().dropped(
                            "overload",
                            item,
                            "overloaded operations are not supported yet",
                        );
                        continue;
                    }

                    match self.operation(name, args, ret, *is_static) {
                        Ok(f) => wit_funcs.push(f),
                        Err(e) => {
                            self.diagnostics
                                .borrow_mut()
                                .dropped(e.kind(), item, e.to_string());
                        }
                    }
                }

                // Constructors map to component constructors.
                MemberKind::Constructor { args } => {
                    if constructor_count > 1 {
                        self.diagnostics.borrow_mut().dropped(
                            "overload",
                            item,
                            "overloaded constructors are not supported yet",
                        );
                        continue;
                    }

                    match self.constructor(owner, args) {
                        Ok(f) => wit_funcs.push(f),
                        Err(e) => {
                            self.diagnostics
                                .borrow_mut()
                                .dropped(e.kind(), item, e.to_string());
                        }
                    }
                }

                _ => {} // TODO
            }
        }
        wit_funcs
    }

    /// Return the WIT function for a (non-overloaded) WebIDL operation.
    fn operation(
        &self,
        name: &str,
        args: &[Argument],
        ret: &Type,
        is_static: bool,
    ) -> Result<wit::Func, Unsupported> {
        let params = self.params(args)?;
        let ok_type = match ret {
            Type::Undefined => None,
            t => Some(self.type_to_wit(t, Pos::Result)?),
        };

        let wit_name = names::identifier_to_name(name, Case::Camel);
        Ok(wit::Func {
            name: wit_name.label,
            external_id: wit_name.external_id,
            annotations: wit::FuncAnnotations::method(is_static),
            params,
            result: Some(self.result_type(ok_type, Some(self.error_type()))),
            docs: "".into(), // TODO(docs)
        })
    }

    /// Return the WIT constructor for a (non-overloaded) WebIDL constructor.
    fn constructor(&self, owner: &str, args: &[Argument]) -> Result<wit::Func, Unsupported> {
        let params = self.params(args)?;
        let resource_type = self.defined_type(names::identifier_to_label(owner));
        assert!(resource_type.has_resource);
        Ok(wit::Func {
            name: "constructor".into(),
            external_id: None,
            annotations: wit::FuncAnnotations::constructor(),
            params,
            result: Some(self.result_type(Some(resource_type), Some(self.error_type()))),
            docs: "".into(), // TODO(docs)
        })
    }

    /// Return the WIT params for the arguments of an operation or constructor.
    fn params(&self, args: &[Argument]) -> Result<Vec<(String, wit::Type)>, Unsupported> {
        let mut params: Vec<(String, wit::Type)> = Vec::new();
        for arg in args.iter() {
            if arg.variadic {
                return Err(Unsupported::Unsupported("variadic arguments".into()));
            }
            let mut ty = self.type_to_wit(&arg.ty, Pos::Param)?;
            // Handle optional args, but make sure we don't produce option<option<T>>.
            if arg.optional && !matches!(ty.kind, wit::TypeKind::Option(_)) {
                ty = self.option_type(ty);
            }
            params.push((names::identifier_to_label(arg.name), ty));
        }
        Ok(params)
    }

    fn type_to_wit(&self, t: &Type, pos: Pos) -> Result<wit::Type, Unsupported> {
        use wit::TypeKind as TK;

        Ok(match t {
            Type::Any => return self.js_value_type(pos),
            Type::Undefined => return Err(Unsupported::Unsupported("undefined".into())),
            Type::Boolean => self.scalar_type(TK::Bool),
            Type::Byte => self.scalar_type(TK::S8),
            Type::Octet => self.scalar_type(TK::U8),
            Type::Short => self.scalar_type(TK::S16),
            Type::UnsignedShort => self.scalar_type(TK::U16),
            Type::Long => self.scalar_type(TK::S32),
            Type::UnsignedLong => self.scalar_type(TK::U32),
            Type::LongLong | Type::UnsignedLongLong => self.scalar_type(TK::F64),
            Type::Float => self.scalar_type(TK::F32),
            Type::Double => self.scalar_type(TK::F64),
            Type::BigInt => self.scalar_type(TK::S64),
            Type::DOMString | Type::USVString | Type::ByteString => self.scalar_type(TK::String),
            Type::Object => return self.object_type(pos),
            Type::Symbol => return Err(Unsupported::Unknown("Symbol".into())),
            Type::Sequence(t) | Type::FrozenArray(t) | Type::ObservableArray(t) => {
                self.list_type(self.type_to_wit(t, pos)?)
            }
            Type::AsyncSequence(_) => {
                return Err(Unsupported::Unsupported("async_sequence".into()));
            }
            Type::Record(k, v) => match pos {
                Pos::Param => return Err(Unsupported::UnsupportedAsParam("record<K, V>".into())),
                Pos::Result => self.map_type(self.type_to_wit(k, pos)?, self.type_to_wit(v, pos)?),
            },
            Type::Promise(_) => return Err(Unsupported::Unsupported("Promise".into())),
            Type::Union(_) => self.union_type(t, None, pos)?,
            Type::Nullable(t) => self.option_type(self.type_to_wit(t, pos)?),
            Type::Named(n) => self.named_webidl_type(n, pos)?,
        })
    }

    fn scalar_type(&self, kind: wit::TypeKind) -> wit::Type {
        wit::Type {
            kind: kind,
            has_resource: false,
        }
    }

    fn named_webidl_type(&self, ident: &str, pos: Pos) -> Result<wit::Type, Unsupported> {
        use wit::TypeKind as TK;

        // Early-out with several well-known named WebIDL types
        match ident {
            // Typed arrays map to component numeric lists
            "Int8Array" => return Ok(self.scalar_list_type(TK::S8)),
            "Uint8Array" => return Ok(self.scalar_list_type(TK::U8)),
            "Int16Array" => return Ok(self.scalar_list_type(TK::S16)),
            "Uint16Array" => return Ok(self.scalar_list_type(TK::U16)),
            "Int32Array" => return Ok(self.scalar_list_type(TK::S32)),
            "Uint32Array" => return Ok(self.scalar_list_type(TK::U32)),
            "Float32Array" => return Ok(self.scalar_list_type(TK::F32)),
            "Float64Array" => return Ok(self.scalar_list_type(TK::F64)),
            "BigInt64Array" => return Ok(self.scalar_list_type(TK::S64)),
            "BigUint64Array" => return Ok(self.scalar_list_type(TK::U64)),

            // These three are typedefs that encompass a buffer-y thing, all
            // of which work fine in param position (as they can be converted
            // to a Uint8Array) but not in result position without doing some
            // kind of obnoxious union of resource types, which probably
            // wouldn't round-trip the way we want?
            //
            // TODO: See if these are actually returned and see if we need to
            // improve the ergonomics of those APIs.
            _ if WELL_KNOWN_TYPEDEFS.contains(&ident) => match pos {
                Pos::Param => return Ok(self.scalar_list_type(TK::U8)),
                Pos::Result => return Err(Unsupported::UnsupportedAsResult(ident.into())),
            },

            // It's not possible to satisfy a lowered Uint8ClampedArray param
            // because no component type maps to it, but a Uint8ClampedArray
            // result maps to list<u8> just fine. Ditto for Float16Array with
            // list<f32>.
            "Uint8ClampedArray" => match pos {
                Pos::Param => return Err(Unsupported::UnsupportedAsParam(ident.into())),
                Pos::Result => return Ok(self.scalar_list_type(TK::U8)),
            },
            "Float16Array" => match pos {
                Pos::Param => return Err(Unsupported::UnsupportedAsParam(ident.into())),
                Pos::Result => return Ok(self.scalar_list_type(TK::F32)),
            },

            "WindowProxy" => return self.named_webidl_type("Window", pos),

            _ => {}
        }

        // If the name corresponds to a resource type, we can use it but must
        // be mindful of borrow vs. own in params vs. results.
        let wit_name = names::identifier_to_label(ident);
        if matches!(
            self.defined_types.borrow().get(&wit_name),
            Some((wit::TypeDef::Resource(_), _))
        ) {
            return Ok(match pos {
                Pos::Param => self.borrow_type(wit_name),
                Pos::Result => self.defined_type(wit_name),
            });
        }

        // If the name corresponds to a typedef, we can choose to either
        // generate a new WIT type definition for it using the typedef's name,
        // or treat the typedef as if it was written inline.
        if let Some(target) = self.defs.typedefs.get(ident) {
            // Strip the null-ness so we can identify the overall kind of type
            // we are looking at.
            let non_null = match target {
                Type::Nullable(t) => t.as_ref(),
                t => t,
            };
            return match non_null {
                // Union typedefs are turned into WIT unions.
                Type::Union(_) => self.union_type(target, Some(ident), pos),
                // For everything else the typedef name is ignored.
                _ => self.type_to_wit(target, pos),
            };
        }

        Err(Unsupported::Unknown(ident.into()))
    }

    fn js_value_type(&self, pos: Pos) -> Result<wit::Type, Unsupported> {
        self.named_webidl_type("js-value", pos)
    }

    fn object_type(&self, pos: Pos) -> Result<wit::Type, Unsupported> {
        self.named_webidl_type("object", pos)
    }

    fn error_type(&self) -> wit::Type {
        wit::Type {
            kind: wit::TypeKind::Defined("error".into()),
            has_resource: true,
        }
    }

    fn list_type(&self, elem: wit::Type) -> wit::Type {
        wit::Type {
            has_resource: elem.has_resource,
            kind: wit::TypeKind::List(Box::new(elem)),
        }
    }

    fn scalar_list_type(&self, elem: wit::TypeKind) -> wit::Type {
        self.list_type(self.scalar_type(elem))
    }

    fn option_type(&self, inner: wit::Type) -> wit::Type {
        wit::Type {
            has_resource: inner.has_resource,
            kind: wit::TypeKind::Option(Box::new(inner)),
        }
    }

    fn map_type(&self, k: wit::Type, v: wit::Type) -> wit::Type {
        wit::Type {
            has_resource: k.has_resource || v.has_resource,
            kind: wit::TypeKind::Map(Box::new(k), Box::new(v)),
        }
    }

    fn result_type(&self, v: Option<wit::Type>, e: Option<wit::Type>) -> wit::Type {
        let mut has_resource = false;
        if let Some(v) = &v {
            has_resource = has_resource || v.has_resource;
        }
        if let Some(e) = &e {
            has_resource = has_resource || e.has_resource;
        }
        wit::Type {
            kind: wit::TypeKind::Result(v.map(|v| Box::new(v)), e.map(|e| Box::new(e))),
            has_resource,
        }
    }

    // Unions need to synthesize a WIT union type definition and then refer to
    // it by name. `t` must be either a `Union` or `Nullable(Union)`.
    fn union_type(
        &self,
        t: &Type,
        webidl_name: Option<&str>,
        pos: Pos,
    ) -> Result<wit::Type, Unsupported> {
        assert!(match t {
            Type::Nullable(inner) => matches!(**inner, Type::Union(_)),
            t => matches!(t, Type::Union(_)),
        });

        // Flatten WebIDL types to a single list and extract nullability.
        let mut flattened_types: Vec<&Type> = Vec::new();
        let mut nullable = false;
        self.flatten_union(t, &mut flattened_types, &mut nullable);

        // Convert flattened WebIDL types to WIT types and deduplicate them.
        let mut unique_wit_types: Vec<wit::Type> = Vec::new();
        let mut has_resource = false;
        for ft in flattened_types.iter() {
            let wit_type = self.type_to_wit(*ft, pos)?;
            has_resource = has_resource || wit_type.has_resource;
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

        // Sort cases to ensure that all equivalent (inline) WebIDL unions get
        // merged.
        unique_wit_types.sort_by_cached_key(|t| {
            (
                self.union_case_rank(t),
                union_case_label(t).to_ascii_lowercase(),
            )
        });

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
        let mut union_name = match webidl_name {
            Some(typedef) => names::identifier_to_label(typedef),
            None => case_names.join("-or-"),
        };
        if pos == Pos::Result && has_resource {
            union_name.push_str("-result");
        }
        self.define_type(
            wit::TypeDef::Union {
                name: union_name.clone(),
                cases: cases,
                docs: "".into(),
            },
            has_resource,
        );

        let union_type = self.defined_type(union_name);
        Ok(match nullable {
            true => self.option_type(union_type),
            false => union_type,
        })
    }

    /// For sorting union cases in a predictable order that doesn't depend on
    /// the order in WebIDL.
    fn union_case_rank(&self, t: &wit::Type) -> u8 {
        use wit::TypeKind as TK;

        // Is there REALLY no way in Rust to just get at the index of a variant case?????
        match &t.kind {
            TK::Bool => 0,
            TK::S8 => 1,
            TK::U8 => 2,
            TK::S16 => 3,
            TK::U16 => 4,
            TK::S32 => 5,
            TK::U32 => 6,
            TK::S64 => 7,
            TK::U64 => 8,
            TK::F32 => 9,
            TK::F64 => 10,
            TK::String => 11,
            TK::List(_) => 12,
            TK::Option(_) => 13,
            TK::Result(..) => 14,
            TK::Map(..) => 15,
            TK::Borrow(_) => 16,
            TK::Defined(_) => 17,
        }
    }

    fn defined_type(&self, name: impl Into<String>) -> wit::Type {
        let name = name.into();
        let has_resource = self.defined_types.borrow().get(&name.clone()).unwrap().1;
        wit::Type {
            kind: wit::TypeKind::Defined(name),
            has_resource,
        }
    }

    fn borrow_type(&self, name: impl Into<String>) -> wit::Type {
        let name = name.into();
        let has_resource = self.defined_types.borrow().get(&name.clone()).unwrap().1;
        wit::Type {
            kind: wit::TypeKind::Borrow(name),
            has_resource,
        }
    }

    fn to_string_func(&self) -> wit::Func {
        wit::Func {
            name: "to-string".into(),
            external_id: None,
            annotations: wit::FuncAnnotations::method(false),
            params: Vec::new(),
            result: Some(self.scalar_type(wit::TypeKind::String)),
            docs: "".into(), // TODO(docs)
        }
    }

    /// Save a new type definition, or emit an error if the name conflicts with
    /// an existing type.
    fn define_type(&self, td: wit::TypeDef, has_resource: bool) {
        let mut defined_types = self.defined_types.borrow_mut();
        match defined_types.get(td.name()) {
            Some((existing, _)) => {
                if *existing != td {
                    self.diagnostics.borrow_mut().error(
                        "type-conflict",
                        td.name(),
                        "two different types were generated with this name",
                    );
                }
            }
            None => {
                defined_types.insert(td.name().clone(), (td, has_resource));
            }
        }
    }

    /// Computes the flattened member types of a union, per WebIDL: nested
    /// unions and typedefs are expanded, and nullability is extracted into
    /// `nullable`.
    fn flatten_union<'t, 's>(
        &'t self,
        t: &'t Type<'s>,
        out: &mut Vec<&'t Type<'s>>,
        nullable: &mut bool,
    ) where
        'a: 's,
    {
        match t {
            Type::Union(members) => {
                for m in members.iter() {
                    self.flatten_union(m, out, nullable);
                }
            }
            Type::Nullable(t) => {
                *nullable = true;
                self.flatten_union(t, out, nullable);
            }
            Type::Named(n) if !WELL_KNOWN_TYPEDEFS.contains(n) => match self.defs.typedefs.get(n) {
                Some(target) => self.flatten_union(target, out, nullable),
                None => out.push(t),
            },
            _ => out.push(t),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pos {
    Param,
    Result,
}

/// Derives a WIT name from a WIT type for the members of a WebIDL union.
fn union_case_label(t: &wit::Type) -> String {
    use wit::TypeKind as TK;

    match &t.kind {
        TK::Bool => "bool".into(),
        TK::S8 => "s8".into(),
        TK::U8 => "u8".into(),
        TK::S16 => "s16".into(),
        TK::U16 => "u16".into(),
        TK::S32 => "s32".into(),
        TK::U32 => "u32".into(),
        TK::S64 => "s64".into(),
        TK::U64 => "u64".into(),
        TK::F32 => "f32".into(),
        TK::F64 => "f64".into(),
        TK::String => "string".into(),
        TK::List(t) => format!("{}-list", union_case_label(t)),
        TK::Map(k, v) => format!("{}-{}-map", union_case_label(k), union_case_label(v)),
        TK::Defined(n) | TK::Borrow(n) => names::identifier_to_label(n),
        TK::Option(_) | TK::Result(..) => unreachable!(),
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
            Unsupported::Unsupported(n) => write!(f, "{n} is not supported yet"),
            Unsupported::UnsupportedAsParam(n) => {
                write!(f, "`{n}` is not supported as a param")
            }
            Unsupported::UnsupportedAsResult(n) => {
                write!(f, "`{n}` is not supported as a result")
            }
        }
    }
}
