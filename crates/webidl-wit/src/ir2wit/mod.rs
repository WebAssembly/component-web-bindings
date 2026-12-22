pub mod names;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
};

use crate::{
    diagnostics::DiagnosticsBuilder,
    ir::{Argument, Defs, Exposure, Interface, Member, MemberKind, Type},
    ir2wit::names::Case,
    metadata, wit,
};

const PROMISE: &str = "promise";
const PROMISE_ANY: &str = "promise-js-value";
const REJECTED: &str = "rejected";

const MAX_VARIADIC_ARGS: usize = 16;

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
) -> Option<(wit::Package, metadata::Metadata)> {
    let mut g = Generator::new(defs, diagnostics);
    g.generate(global)
}

struct Generator<'a> {
    defs: &'a Defs<'a>,
    /// Types synthesized while generating (e.g. unions). Keys are WIT names,
    /// values are the the typedef and a bool for whether the typedef contains
    /// a resource type. All must be added to the wasm:js/global interface.
    defined_types: RefCell<BTreeMap<String, (wit::TypeDef, /* has_resource */ bool)>>,
    /// Callback types synthesized during generation. Keys are WIT names,
    /// values are the "callback" and "callback impl" resource types that must
    /// be imported from wasm:js/callbacks and exported by the guest
    /// respectively.
    callbacks: RefCell<BTreeMap<String, (wit::Resource, wit::Resource)>>,
    /// Names of WebIDL dictionaries currently being processed, used to detect
    /// circular dependencies.
    dictionaries_in_progress: RefCell<Vec<String>>,
    /// Variadic operations that were unrolled, for the metadata file.
    variadics: RefCell<Vec<metadata::Variadic>>,
    /// Constants, for the metadata file.
    constants: RefCell<Vec<metadata::Constant>>,
    /// Enums, for the metadata file.
    enums: RefCell<BTreeSet<&'a str>>,
    diagnostics: RefCell<&'a mut DiagnosticsBuilder>,
}

impl<'a> Generator<'a> {
    pub fn new(defs: &'a Defs<'a>, diagnostics: &'a mut DiagnosticsBuilder) -> Generator<'a> {
        Generator {
            defs,
            defined_types: BTreeMap::new().into(),
            callbacks: BTreeMap::new().into(),
            dictionaries_in_progress: Vec::new().into(),
            variadics: Vec::new().into(),
            constants: Vec::new().into(),
            enums: BTreeSet::new().into(),
            diagnostics: diagnostics.into(),
        }
    }

    pub fn generate(&mut self, global: &str) -> Option<(wit::Package, metadata::Metadata)> {
        let defs = self.defs;
        let mut wit_global_interface = wit::Interface {
            name: "global".into(),
            ..Default::default()
        };
        let mut wit_callbacks_interface = wit::Interface {
            name: "callbacks".into(),
            ..Default::default()
        };
        let mut world = wit::World {
            name: names::identifier_to_label(global),
            imports: vec![
                wit::WorldItem::named("global"),
                wit::WorldItem::named("callbacks"),
            ],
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

            let wit_resource_funcs =
                self.members(interface.name, &exposed_members, Owner::Resource);
            let Some((wit::TypeDef::Resource(r), _)) =
                self.defined_types.get_mut().get_mut(&wit_name.label)
            else {
                unreachable!("{} should be a defined resource type", wit_name.label);
            };
            r.members = wit_resource_funcs;
        }

        // Also convert WebIDL namespaces to WIT interfaces.
        let mut wit_interfaces_from_namespaces: Vec<wit::Interface> = Vec::new();
        for (_, namespace) in &defs.namespaces {
            if !namespace.ext.exposure().exposed(&global_names) {
                continue;
            }
            let exposed_members: Vec<&Member> = namespace
                .members
                .iter()
                .filter(|m| m.exposure == Exposure::None || m.exposure.exposed(&global_names))
                .collect();
            let wit_funcs = self.members(namespace.name, &exposed_members, Owner::Namespace);
            if wit_funcs.is_empty() {
                self.diagnostics.borrow_mut().dropped(
                    "empty-namespace",
                    namespace.name,
                    "namespace has no supported members",
                );
                continue;
            }

            // All defined types must be `use`'d from the global.
            let mut type_names: BTreeSet<String> = BTreeSet::new();
            collect_type_names_for_funcs(&mut type_names, wit_funcs.iter());

            let label = names::identifier_to_label(namespace.name);
            wit_interfaces_from_namespaces.push(wit::Interface {
                name: label.clone(),
                uses: vec![wit::Use {
                    interface: "global".into(),
                    names: type_names.into_iter().map(|n| (n, None)).collect(),
                }],
                funcs: wit_funcs,
                ..Default::default()
            });
            world.imports.push(wit::WorldItem::Named {
                name: label,
                external_id: Some(format!("wasm:js/global/{}", namespace.name)),
            });
        }

        // Transfer all defined types to the wasm:js/global interface.
        for (td, _) in self.defined_types.borrow().values() {
            wit_global_interface.types.push(td.clone());
        }

        // Add callback types to the wasm:js/callbacks interface and callback
        // impls to the world's exports.
        let mut callback_names: Vec<String> = Vec::new();
        let mut callback_signature_type_names: BTreeSet<String> = BTreeSet::new();
        for (name, (callback, callback_impl)) in self.callbacks.take() {
            assert!(name == callback.name && name == callback_impl.name);
            if self.defined_types.get_mut().contains_key(&name) {
                self.diagnostics.borrow_mut().error(
                    "type-conflict",
                    &name,
                    "a callback has the same name as another type",
                );
                continue;
            }

            // Also track which types were used by the callback impls.
            for f in callback_impl.members.iter() {
                for (_, param_type) in f.params.iter() {
                    collect_type_names(param_type, &mut callback_signature_type_names);
                }
                if let Some(result_type) = &f.result {
                    collect_type_names(result_type, &mut callback_signature_type_names);
                }
            }

            wit_callbacks_interface
                .types
                .push(wit::TypeDef::Resource(callback));
            world
                .exports
                .push(wit::WorldItem::TypeDef(wit::TypeDef::Resource(
                    callback_impl,
                )));
            callback_names.push(name);
        }

        // The wasm:js/global interface must `use` all the callback types, and
        // the world must `use` any types from `wasm:js/global` that appear in
        // the callback impls' functions.
        wit_global_interface.uses.push(wit::Use {
            interface: "callbacks".into(),
            names: callback_names.into_iter().map(|n| (n, None)).collect(),
        });
        world.uses.push(wit::Use {
            interface: "global".into(),
            names: callback_signature_type_names
                .into_iter()
                .map(|n| (n, None))
                .collect(),
        });

        // Assemble the final package.
        let mut interfaces = vec![wit_global_interface, wit_callbacks_interface];
        interfaces.extend(wit_interfaces_from_namespaces);
        let mut p = wit::Package {
            name: "wasm:js".into(),
            interfaces,
            worlds: vec![world],
        };
        p.sort();
        let mut enums: Vec<metadata::Enum> = Vec::new();
        for name in self.enums.take() {
            enums.push(metadata::Enum {
                name: names::identifier_to_label(name),
                values: defs.enums[name]
                    .values
                    .iter()
                    .map(|v| v.to_string())
                    .collect(),
            });
        }
        let metadata = metadata::Metadata {
            variadics: self.variadics.take(),
            constants: self.constants.take(),
            enums,
        };
        Some((p, metadata))
    }

    // Return the WIT functions for a given interface or namespace.
    fn members(&self, owner: &str, members: &[&Member], owner_kind: Owner) -> Vec<wit::Func> {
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
                // Constants go into the metadata file instead of WIT so that
                // they can be emitted in bindings as true native constants.
                MemberKind::Const { name, ty, value } => {
                    // All WebIDL constants in practice are integers in
                    // decimal or hex.
                    let parsed = match value.strip_prefix("0x") {
                        Some(hex) => i64::from_str_radix(hex, 16),
                        None => value.parse::<i64>(),
                    };
                    let value = parsed.unwrap_or_else(|_| {
                        panic!("unsupported constant value {value} for {item}")
                    });
                    let (interface, resource) = metadata_owner(owner, owner_kind);
                    self.constants.borrow_mut().push(metadata::Constant {
                        interface,
                        resource,
                        name: names::identifier_to_label(name),
                        ty: self.const_type(ty).into(),
                        value,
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
                        let wit_type_param = match self.type_to_wit(ty, Pos::Param { own: true }) {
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

                    let annotations = match owner_kind {
                        Owner::Resource => wit::FuncAnnotations::method(*is_static),
                        Owner::Namespace => wit::FuncAnnotations::default(),
                    };
                    match self.operation(name, args, ret, annotations) {
                        Ok((funcs, is_variadic)) => {
                            wit_funcs.extend(funcs);
                            if is_variadic {
                                let (interface, resource) = metadata_owner(owner, owner_kind);
                                self.variadics.borrow_mut().push(metadata::Variadic {
                                    interface,
                                    resource,
                                    name: names::identifier_to_label(name),
                                });
                            }
                        }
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

    /// Return the WIT function(s) for a (non-overloaded) WebIDL operation.
    /// Due to our weird unrolling of variadics, this can return more than one
    /// function.
    fn operation(
        &self,
        ident: &str,
        args: &[Argument],
        ret: &Type,
        annotations: wit::FuncAnnotations,
    ) -> Result<(Vec<wit::Func>, bool), Unsupported> {
        let variadic_arg = args.last().filter(|a| a.variadic);
        let fixed_args = match variadic_arg {
            Some(_) => &args[..args.len() - 1],
            None => args,
        };

        let fixed_params = self.params(fixed_args, Pos::Param { own: false })?;
        let ok_type = match ret {
            Type::Undefined => None,
            t => Some(self.type_to_wit(t, Pos::Result)?),
        };
        let result = self.result_type(ok_type, Some(self.error_type()));
        let wit_name = names::identifier_to_name(ident, Case::Camel);

        // If we do not have a variadic arg, return just the base function.
        let Some(variadic_arg) = variadic_arg else {
            return Ok((
                vec![wit::Func {
                    name: wit_name.label,
                    external_id: wit_name.external_id,
                    annotations,
                    params: fixed_params,
                    result: Some(result),
                    docs: "".into(), // TODO(docs)
                }],
                false,
            ));
        };

        let variadic_type = self.type_to_wit(&variadic_arg.ty, Pos::Param { own: false })?;
        let variadic_label = names::identifier_to_label(variadic_arg.name);
        let mut funcs: Vec<wit::Func> = Vec::new();
        for count in 0..=MAX_VARIADIC_ARGS {
            let mut unrolled_params = fixed_params.clone();
            for i in 1..=count {
                unrolled_params.push((format!("{variadic_label}-{i}"), variadic_type.clone()));
            }
            funcs.push(wit::Func {
                name: format!("{}-{count}", wit_name.label),
                external_id: Some(ident.to_string()),
                annotations: annotations.clone(),
                params: unrolled_params,
                result: Some(result.clone()),
                docs: "".into(), // TODO(docs)
            });
        }
        Ok((funcs, true))
    }

    /// Return the WIT constructor for a (non-overloaded) WebIDL constructor.
    fn constructor(&self, owner: &str, args: &[Argument]) -> Result<wit::Func, Unsupported> {
        let params = self.params(args, Pos::Param { own: false })?;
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

    /// Return the WIT constructor shared by callbacks and callback impls.
    fn callback_constructor(&self) -> wit::Func {
        wit::Func {
            name: "constructor".into(),
            external_id: None,
            annotations: wit::FuncAnnotations::constructor(),
            params: vec![("rep".into(), self.scalar_type(wit::TypeKind::U64))],
            result: None,
            docs: "".into(), // TODO(docs)
        }
    }

    /// Return the type for a WebIDL callback or callback interface. This will
    /// register the type in self.callbacks instead of self.defined_types.
    fn callback_type(&self, ident: &str, pos: Pos) -> Result<wit::Type, Unsupported> {
        let label = names::identifier_to_label(ident);
        let exists = self.callbacks.borrow().contains_key(&label);
        if !exists {
            // Callback params can take resource types as own instead of borrow,
            // which is generally better for bindings.
            let (args, ret) = self.callback_signature(ident)?;
            let params = self.params(args, Pos::Param { own: true })?;
            let ok_type = match ret {
                Type::Undefined => None,
                Type::Promise(t) => Some(self.promise_or_value_type(t, Pos::Result)?),
                t => Some(self.type_to_wit(t, Pos::Result)?),
            };
            self.define_callback(label.clone(), params, ok_type)?;
        }

        let kind = match pos {
            Pos::Param { own: false } => wit::TypeKind::Borrow(label),
            Pos::Param { own: true } | Pos::Result => wit::TypeKind::Defined(label),
        };
        Ok(wit::Type {
            kind,
            has_resource: true,
        })
    }

    /// Saves a callback and its callback impl for later, unless a callback
    /// with this name already exists. The impl's `call` method takes `params`
    /// and returns `result<ok_type, error>`.
    ///
    /// This does not go into defined_types because it gets defined on
    /// wasm:js/callbacks instead of wasm:js/global, but it gets checked for
    /// duplicates in a similar fashion.
    fn define_callback(
        &self,
        label: String,
        params: Vec<(String, wit::Type)>,
        ok_type: Option<wit::Type>,
    ) -> Result<(), Unsupported> {
        if self.callbacks.borrow().contains_key(&label) {
            return Ok(());
        }

        let call_func = wit::Func {
            name: "call".into(),
            external_id: None,
            annotations: wit::FuncAnnotations::method(false),
            params,
            result: Some(self.result_type(ok_type, Some(self.error_type()))),
            docs: "".into(), // TODO(docs)
        };
        let callback = wit::Resource {
            name: label.clone(),
            external_id: None,
            parent: None,
            members: vec![self.callback_constructor()],
            docs: Vec::new(),
        };
        let callback_impl = wit::Resource {
            name: label.clone(),
            external_id: None,
            parent: None,
            members: vec![self.callback_constructor(), call_func],
            docs: Vec::new(),
        };
        self.callbacks
            .borrow_mut()
            .insert(label, (callback, callback_impl));
        Ok(())
    }

    /// Returns a handle to the promise resource for `Promise<t>`, defining
    /// the resource and its `then` callbacks if necessary.
    fn promise_type(&self, fulfilled_type: &Type, pos: Pos) -> Result<wit::Type, Unsupported> {
        let fulfilled_type_wit = match fulfilled_type {
            Type::Undefined => None,
            t => Some(self.type_to_wit(t, Pos::Result)?),
        };
        let (label, fulfilled_label) = match &fulfilled_type_wit {
            None => (PROMISE.to_string(), "fulfilled".to_string()),
            Some(vt) => {
                let suffix = promise_suffix(vt);
                (format!("promise-{suffix}"), format!("fulfilled-{suffix}"))
            }
        };

        let exists = self.defined_types.borrow().contains_key(&label);
        if !exists {
            // Defines the promise's resource type. We do this before we define
            // its callbacks because a) the callbacks' type names are
            // predictable, and b) the callbacks need Promise<any>, but
            // defining that first causes us to infinitely recurse.
            self.define_type(
                wit::TypeDef::Resource(wit::Resource {
                    name: label.clone(),
                    external_id: (label != PROMISE).then(|| "Promise".into()),
                    parent: None,
                    members: vec![wit::Func {
                        name: "then".into(),
                        external_id: None,
                        annotations: wit::FuncAnnotations::method(false),
                        params: vec![
                            (
                                "on-fulfilled".into(),
                                self.option_type(wit::Type {
                                    kind: wit::TypeKind::Borrow(fulfilled_label.clone()),
                                    has_resource: true,
                                }),
                            ),
                            (
                                "on-rejected".into(),
                                self.option_type(wit::Type {
                                    kind: wit::TypeKind::Borrow(REJECTED.into()),
                                    has_resource: true,
                                }),
                            ),
                        ],
                        result: Some(self.result_type(
                            Some(wit::Type {
                                kind: wit::TypeKind::Defined(PROMISE_ANY.into()),
                                has_resource: true,
                            }),
                            Some(self.error_type()),
                        )),
                        docs: "".into(), // TODO(docs)
                    }],
                    docs: Vec::new(),
                }),
                true,
            );

            // Define fulfilled/rejected callback resource types, both of which
            // allow guest code to return option<any | Promise<any>>. This also
            // defines Promise<any> itself.
            let any_or_promise_any =
                self.option_type(self.promise_or_value_type(&Type::Any, Pos::Result)?);
            self.define_callback(
                fulfilled_label,
                match fulfilled_type_wit {
                    None => Vec::new(),
                    Some(vt) => vec![("value".into(), vt)],
                },
                Some(any_or_promise_any.clone()),
            )?;
            self.define_callback(
                REJECTED.into(),
                vec![("reason".into(), self.js_value_type(Pos::Result)?)],
                Some(any_or_promise_any),
            )?;
        }

        Ok(match pos {
            Pos::Param { own: false } => self.borrow_type(label),
            Pos::Param { own: true } | Pos::Result => self.defined_type(label),
        })
    }

    /// When passing a Promise value to the host, you can always pass either a
    /// T or a Promise that resolves to T. We make unions for these cases.
    fn promise_or_value_type(&self, t: &Type, pos: Pos) -> Result<wit::Type, Unsupported> {
        let promise = self.promise_type(t, pos)?;
        if *t == Type::Undefined {
            // No need for a union because we can just use `option`.
            return Ok(self.option_type(promise));
        }

        let mut flattened_types: Vec<&Type> = Vec::new();
        let mut nullable = false;
        self.flatten_webidl_union(t, &mut flattened_types, &mut nullable);

        // flatten_union doesn't necessarily avoid WIT unions - for example, if
        // it comes up with WebIDL `any`, that may map to WIT `js-value`. If we
        // want to make a union of that and other WIT types, then we have to
        // avoid nesting somehow, so we flatten one more time at the WIT level.
        let mut case_types: Vec<wit::Type> = vec![promise];
        for ft in flattened_types {
            case_types.push(self.type_to_wit(ft, pos)?);
        }
        let union_type = self.define_union(self.flatten_wit_union(case_types), None, pos);
        Ok(match nullable {
            true => self.option_type(union_type),
            false => union_type,
        })
    }

    /// Abstracts over both callback functions and callback interfaces in
    /// WebIDL to get the params / results.
    fn callback_signature(
        &self,
        ident: &str,
    ) -> Result<(&Vec<Argument<'a>>, &'a Type<'a>), Unsupported> {
        if let Some(c) = self.defs.callbacks.get(ident) {
            return Ok((&c.args, &c.ret));
        }

        let c = &self.defs.callback_interfaces[ident];
        let op = c.members.iter().find_map(|m| match &m.kind {
            MemberKind::Operation {
                args,
                ret,
                is_static: false,
                ..
            } => Some((args, ret)),
            _ => None,
        });
        match op {
            Some(op) => Ok(op),
            None => {
                return Err(Unsupported::Unsupported(
                    "callback interface with no operations".into(),
                ));
            }
        }
    }

    /// Return the WIT params for the arguments of an operation, constructor,
    /// or callback. Somewhat confusingly, you can pass [Pos::Result] if you
    /// like; this will treat the param types as if they were in results, which
    /// in practice just means resource values are owned instead of borrowed.
    fn params(&self, args: &[Argument], pos: Pos) -> Result<Vec<(String, wit::Type)>, Unsupported> {
        let mut params: Vec<(String, wit::Type)> = Vec::new();
        for arg in args.iter() {
            if arg.variadic {
                return Err(Unsupported::Unsupported("variadic arguments".into()));
            }
            let mut ty = self.type_to_wit(&arg.ty, pos)?;
            // Handle optional args, but make sure we don't produce option<option<T>>.
            if arg.optional && !matches!(ty.kind, wit::TypeKind::Option(_)) {
                ty = self.option_type(ty);
            }
            params.push((names::identifier_to_label(arg.name), ty));
        }
        Ok(params)
    }

    /// Because WebIDL constants are not actually mapped to JS functions, we
    /// can map straight from the WebIDL type to the most appropriate WIT type.
    fn const_type(&self, t: &Type) -> &'static str {
        match t {
            Type::Byte => "s8",
            Type::Octet => "u8",
            Type::Short => "s16",
            Type::UnsignedShort => "u16",
            Type::Long => "s32",
            Type::UnsignedLong => "u32",
            Type::LongLong => "s64",
            Type::UnsignedLongLong => "u64",
            Type::Named(n) => self.const_type(&self.defs.typedefs[n]),
            t => panic!("unsupported constant type {t:?}"),
        }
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
                Pos::Param { .. } => {
                    return Err(Unsupported::UnsupportedAsParam("record<K, V>".into()));
                }
                Pos::Result => self.map_type(self.type_to_wit(k, pos)?, self.type_to_wit(v, pos)?),
            },
            Type::Promise(t) => match pos {
                // TODO: This is maybe right but definitely confusing. There's
                // nothing about ownership that determines whether we use
                // `Promise<T>` vs. `T | Promise<T>`; it's just a matter of
                // where we happen to use the various forms of Pos.
                Pos::Param { own: false } => self.promise_or_value_type(t, pos)?,
                Pos::Param { own: true } | Pos::Result => self.promise_type(t, pos)?,
            },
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

        // Early-out with several well-known named WebIDL types.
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
                Pos::Param { .. } => return Ok(self.scalar_list_type(TK::U8)),
                Pos::Result => return Err(Unsupported::UnsupportedAsResult(ident.into())),
            },

            // It's not possible to satisfy a lowered Uint8ClampedArray param
            // because no component type maps to it, but a Uint8ClampedArray
            // result maps to list<u8> just fine. Ditto for Float16Array with
            // list<f32>.
            "Uint8ClampedArray" => match pos {
                Pos::Param { .. } => return Err(Unsupported::UnsupportedAsParam(ident.into())),
                Pos::Result => return Ok(self.scalar_list_type(TK::U8)),
            },
            "Float16Array" => match pos {
                Pos::Param { .. } => return Err(Unsupported::UnsupportedAsParam(ident.into())),
                Pos::Result => return Ok(self.scalar_list_type(TK::F32)),
            },

            "WindowProxy" => return self.named_webidl_type("Window", pos),

            _ => {}
        }

        if let Some(t) = self.resource_type(ident, pos) {
            return Ok(t);
        }

        if self.defs.dictionaries.contains_key(ident) {
            return self.dictionary_type(ident, pos);
        }

        // Enums get a WIT type alias (e.g. `type foo-bar = string;`) and have
        // their actual values emitted in the metadata file at the end.
        if let Some(e) = self.defs.enums.get(ident) {
            self.enums.borrow_mut().insert(e.name);
            let label = names::identifier_to_label(e.name);
            self.define_type(
                wit::TypeDef::Alias {
                    name: label.clone(),
                    ty: self.scalar_type(TK::String),
                    docs: Vec::new(), // TODO(docs)
                },
                false,
            );
            return Ok(self.defined_type(label));
        }

        // If the name corresponds to a callback, we must generate the required
        // resource types per our callback convention.
        if self.defs.callbacks.contains_key(ident)
            || self.defs.callback_interfaces.contains_key(ident)
        {
            return self.callback_type(ident, pos);
        }

        // If the name corresponds to a typedef, we can choose to either
        // generate a new WIT type definition for it using the typedef's name,
        // or treat the typedef as if it was written inline.
        if let Some(target) = self.defs.typedefs.get(ident) {
            // Some typedefs have hand-written WIT instead.
            if let Some(t) = self.typedef_override(ident, pos) {
                return Ok(t);
            }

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

    /// If the WebIDL identifier corresponds to a resource type, return the
    /// appropriate WIT own/borrow type.
    fn resource_type(&self, ident: &str, pos: Pos) -> Option<wit::Type> {
        let wit_name = names::identifier_to_label(ident);
        if !matches!(
            self.defined_types.borrow().get(&wit_name),
            Some((wit::TypeDef::Resource(_), _))
        ) {
            return None;
        }
        Some(match pos {
            Pos::Param { own: false } => self.borrow_type(wit_name),
            Pos::Param { own: true } | Pos::Result => self.defined_type(wit_name),
        })
    }

    /// Hand-written WIT for specific WebIDL typedefs.
    fn typedef_override(&self, ident: &str, pos: Pos) -> Option<wit::Type> {
        match ident {
            "ImageDataArray" => Some(self.define_union(
                vec![
                    self.resource_type("Uint8ClampedArray", pos).unwrap(),
                    self.resource_type("Float16Array", pos).unwrap(),
                ],
                Some(ident),
                pos,
            )),
            _ => None,
        }
    }

    /// Our current strategy for passing "any JS value" is a union of f64,
    /// string, and object. This is really not perfect since it doesn't support
    /// undefined and null, and booleans get lumped in with numbers. So that's
    /// nasty. Gotta figure out something better eventually.
    fn js_value_type(&self, pos: Pos) -> Result<wit::Type, Unsupported> {
        Ok(self.define_union(
            vec![
                self.scalar_type(wit::TypeKind::F64),
                self.scalar_type(wit::TypeKind::String),
                self.object_type(pos)?,
            ],
            Some("js-value"),
            pos,
        ))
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

    fn dictionary_type(&self, ident: &str, pos: Pos) -> Result<wit::Type, Unsupported> {
        // WIT records cannot contain themselves.
        if self
            .dictionaries_in_progress
            .borrow()
            .iter()
            .any(|n| n == ident)
        {
            return Err(Unsupported::Unsupported(format!(
                "recursive dictionary `{ident}`"
            )));
        }

        // Gather all fields and their types.
        self.dictionaries_in_progress
            .borrow_mut()
            .push(ident.to_string());
        let res = self.dictionary_fields(ident, pos);
        self.dictionaries_in_progress.borrow_mut().pop();
        let (fields, has_resource) = res?;

        // WIT records must have at least one field.
        if fields.is_empty() {
            return Err(Unsupported::Unsupported(format!(
                "dictionary `{ident}` with no supported members"
            )));
        }

        let mut name = names::identifier_to_label(ident);
        if pos != (Pos::Param { own: false }) && has_resource {
            name.push_str("-own");
        }
        self.define_type(
            wit::TypeDef::Record {
                name: name.clone(),
                fields,
                docs: Vec::new(), // TODO(docs)
            },
            has_resource,
        );
        Ok(self.defined_type(name))
    }

    /// Gather all fields for a WebIDL dictionary, including those inherited
    /// from parent types.
    fn dictionary_fields(
        &self,
        ident: &str,
        pos: Pos,
    ) -> Result<(Vec<(String, wit::Type)>, bool), Unsupported> {
        let dict = &self.defs.dictionaries[ident];
        let (mut fields, parent_has_resource) = match dict.parent {
            Some(parent) => self.dictionary_fields(parent, pos)?,
            None => (Vec::new(), false),
        };
        let mut has_resource = parent_has_resource;
        for m in dict.members.iter() {
            // TODO: We currently have no equivalent of external-id for record
            // fields, so we just have to reject any fields with names that
            // don't round-trip.
            let wit_name = names::identifier_to_name(m.name, Case::Camel);
            if wit_name.external_id.is_some() {
                return Err(Unsupported::Unsupported(format!(
                    "dictionary member name `{}`",
                    m.name
                )));
            }

            // Get the WIT type.
            let mut ty = match self.type_to_wit(&m.ty, pos) {
                Ok(ty) => ty,

                // If we cannot map the field to WIT, and the field is
                // required, we reject the whole dictionary.
                Err(e) if m.required => return Err(e),

                // But otherwise, we can just drop the field.
                Err(e) => {
                    self.diagnostics.borrow_mut().dropped(
                        e.kind(),
                        format!("{}.{}", dict.name, m.name),
                        e.to_string(),
                    );
                    continue;
                }
            };

            // If the field is optional, wrap it in option<>.
            if !m.required && !matches!(ty.kind, wit::TypeKind::Option(_)) {
                ty = self.option_type(ty);
            }

            has_resource = has_resource || ty.has_resource;
            fields.push((wit_name.label, ty));
        }
        Ok((fields, has_resource))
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
        self.flatten_webidl_union(t, &mut flattened_types, &mut nullable);

        // Convert flattened WebIDL types to WIT types and deduplicate them.
        let mut unique_wit_types: Vec<wit::Type> = Vec::new();
        for ft in flattened_types.iter() {
            let wit_type = self.type_to_wit(*ft, pos)?;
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

        let union_type = self.define_union(unique_wit_types, webidl_name, pos);
        Ok(match nullable {
            true => self.option_type(union_type),
            false => union_type,
        })
    }

    /// Defines a WIT union with the given (already-converted, deduplicated)
    /// cases and returns a reference to it.
    fn define_union(
        &self,
        mut case_types: Vec<wit::Type>,
        webidl_name: Option<&str>,
        pos: Pos,
    ) -> wit::Type {
        // Sort cases to ensure that all equivalent (inline) WebIDL unions get
        // merged.
        case_types.sort_by_cached_key(|t| {
            (
                self.union_case_rank(t),
                union_case_label(t).to_ascii_lowercase(),
            )
        });

        // Build the union type and register it. Because resource types need to
        // be `borrow` in param position and `own` in result position, we
        // unfortunately need to generate distinct unions for each case
        // whenever resource types are involved.
        let mut has_resource = false;
        let mut cases: Vec<wit::UnionCase> = Vec::new();
        for ty in case_types {
            has_resource = has_resource || ty.has_resource;
            let case_name = union_case_label(&ty);
            cases.push(wit::UnionCase {
                name: case_name.clone(),
                ty,
                docs: "".into(), // TODO: docs
            });
        }
        let mut union_name = match webidl_name {
            Some(typedef) => names::identifier_to_label(typedef),
            None => cases
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<&str>>()
                .join("-or-"),
        };
        if pos != (Pos::Param { own: false }) && has_resource {
            union_name.push_str("-own");
        }
        self.define_type(
            wit::TypeDef::Union {
                name: union_name.clone(),
                cases,
                docs: "".into(),
            },
            has_resource,
        );
        self.defined_type(union_name)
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

    /// Flattens a WebIDL union into a list of non-nullable WebIDL types, plus
    /// whether any nullable type was present.
    fn flatten_webidl_union<'t, 's>(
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
                    self.flatten_webidl_union(m, out, nullable);
                }
            }
            Type::Nullable(t) => {
                *nullable = true;
                self.flatten_webidl_union(t, out, nullable);
            }
            Type::Named(n) if !WELL_KNOWN_TYPEDEFS.contains(n) => match self.defs.typedefs.get(n) {
                Some(target) => {
                    assert!(
                        self.typedef_override(n, Pos::Param { own: false })
                            .is_none(), // NOTE: pos doesn't actually matter, we just need to check the Some-ness
                        "overridden typedef {n} cannot be flattened into a union",
                    );
                    self.flatten_webidl_union(target, out, nullable)
                }
                None => out.push(t),
            },
            _ => out.push(t),
        }
    }

    fn flatten_wit_union(&self, case_types: Vec<wit::Type>) -> Vec<wit::Type> {
        let defined_types = self.defined_types.borrow();
        let mut out: Vec<wit::Type> = Vec::with_capacity(case_types.len());
        for t in case_types {
            if let wit::TypeKind::Defined(name) = &t.kind {
                if let Some((wit::TypeDef::Union { cases, .. }, _)) = defined_types.get(name) {
                    out.extend(cases.iter().map(|c| c.ty.clone()));
                    continue;
                }
            }
            out.push(t);
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Owner {
    Resource,
    Namespace,
}

/// Returns the WIT interface and resource (if any) for a member of the given
/// WebIDL interface or namespace, for use in the metadata.
fn metadata_owner(owner: &str, owner_kind: Owner) -> (String, Option<String>) {
    match owner_kind {
        Owner::Resource => ("global".into(), Some(names::identifier_to_label(owner))),
        Owner::Namespace => (names::identifier_to_label(owner), None),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pos {
    Param {
        /// Whether to pass resources as `own` instead of `borrow`.
        own: bool,
    },
    Result,
}

fn collect_type_names_for_funcs<'a>(
    out: &mut BTreeSet<String>,
    funcs: impl IntoIterator<Item = &'a wit::Func>,
) {
    for f in funcs {
        for (_, param_type) in f.params.iter() {
            collect_type_names(param_type, out);
        }
        if let Some(result_type) = &f.result {
            collect_type_names(result_type, out);
        }
    }
}

/// Collects the names of all defined types referenced by a WIT type.
fn collect_type_names(t: &wit::Type, out: &mut BTreeSet<String>) {
    use wit::TypeKind as TK;

    match &t.kind {
        TK::List(t) | TK::Option(t) => collect_type_names(t, out),
        TK::Result(v, e) => {
            if let Some(v) = v {
                collect_type_names(v, out);
            }
            if let Some(e) = e {
                collect_type_names(e, out);
            }
        }
        TK::Map(k, v) => {
            collect_type_names(k, out);
            collect_type_names(v, out);
        }
        TK::Defined(n) | TK::Borrow(n) => {
            out.insert(n.clone());
        }
        _ => {}
    }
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
        // The union itself gets an -own suffix, so it's noise on the cases.
        TK::Defined(n) | TK::Borrow(n) => {
            names::identifier_to_label(n.strip_suffix("-own").unwrap_or(n))
        }
        TK::Option(_) | TK::Result(..) => unreachable!(),
    }
}

/// Derives a suffix that can come after `promise-` or `fulfilled-` for our
/// Promise setup.
fn promise_suffix(t: &wit::Type) -> String {
    use wit::TypeKind as TK;

    match &t.kind {
        TK::Option(t) => format!("optional-{}", promise_suffix(t)),
        TK::List(t) => format!("{}-list", promise_suffix(t)),
        TK::Map(k, v) => format!("map-{}-{}", promise_suffix(k), promise_suffix(v)),
        // Promise values are always owned, so the -own suffix is noise.
        TK::Defined(n) => match n.strip_suffix("-own") {
            Some(n) => n.into(),
            None => n.clone(),
        },
        _ => union_case_label(t),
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
