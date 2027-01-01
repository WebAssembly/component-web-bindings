pub mod names;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
};

use crate::{
    diagnostics::DiagnosticsBuilder,
    infallible::Infallible,
    ir::{Argument, Defs, Exposure, ExtAttrValue, Interface, Member, MemberKind, Namespace, Type},
    ir2wit::names::Case,
    mdn::MdnDocs,
    metadata, wit,
};

const ANY: &str = "any";
const PROMISE: &str = "promise";
const PROMISE_ANY: &str = "promise-any";
const REJECTED: &str = "rejected";

const MAX_VARIADIC_ARGS: usize = 16;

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

/// Index into [Generator::scopes]. Scopes are ordered such that each scope
/// may only `use` types from earlier scopes.
type ScopeId = usize;
/// wasm:js/values, which holds the `any` resource type.
const VALUES: ScopeId = 0;
/// wasm:js/callbacks, which holds the callback resource types.
const CALLBACKS: ScopeId = 1;
/// wasm:js/global, which holds most types.
const GLOBAL: ScopeId = 2;
// After GLOBAL comes one scope per exposed WebIDL namespace, then the world.

/// A WIT interface or world that types and funcs can be emitted into.
struct Scope {
    /// Name of the eventual WIT interface, e.g. `callbacks`
    name: names::Name,
    docs: String,
    types: Vec<wit::TypeDef>,
    funcs: Vec<wit::Func>,
}

/// A [wit::TypeDef] plus metadata needed by the generator.
struct DefinedType {
    def: wit::TypeDef,
    has_resource: bool,
    scope: ScopeId,
}

struct Generator<'a> {
    defs: &'a Defs<'a>,
    /// All named types synthesized while generating (resources, unions,
    /// records, callbacks, etc.), keyed by WIT name.
    defined_types: RefCell<BTreeMap<String, DefinedType>>,
    /// Callback impls exported by the world. These are not in defined_types
    /// because they share names with their callbacks.
    callback_impls: RefCell<Vec<wit::Resource>>,
    scopes: Vec<Scope>,
    /// WebIDL namespace name -> scope, for [LegacyNamespace] interfaces.
    namespace_scopes: HashMap<&'a str, ScopeId>,
    /// Names of WebIDL dictionaries currently being processed, used to detect
    /// circular dependencies.
    dictionaries_in_progress: RefCell<Vec<String>>,
    /// Enums actually referenced in our output.
    emitted_enums: RefCell<BTreeSet<&'a str>>,
    /// Contents of INFALLIBLE_APIS.json.
    infallible: Infallible,
    /// Contents of MDN_DOCS.json.
    mdn: MdnDocs,
    metadata: RefCell<metadata::MetadataBuilder>,
    diagnostics: RefCell<&'a mut DiagnosticsBuilder>,
}

impl<'a> Generator<'a> {
    pub fn new(defs: &'a Defs<'a>, diagnostics: &'a mut DiagnosticsBuilder) -> Generator<'a> {
        let infallible: Infallible = serde_json::from_str(include_str!("../INFALLIBLE_APIS.json"))
            .expect("INFALLIBLE_APIS.json should be valid");
        let mdn: MdnDocs = serde_json::from_str(include_str!("../MDN_DOCS.json"))
            .expect("MDN_DOCS.json should be valid");
        Generator {
            defs,
            infallible,
            mdn,
            defined_types: BTreeMap::new().into(),
            callback_impls: Vec::new().into(),
            scopes: Vec::new(),
            namespace_scopes: HashMap::new(),
            dictionaries_in_progress: Vec::new().into(),
            emitted_enums: BTreeSet::new().into(),
            metadata: metadata::MetadataBuilder::new().into(),
            diagnostics: diagnostics.into(),
        }
    }

    pub fn generate(&mut self, global: &str) -> Option<(wit::Package, metadata::Metadata)> {
        let defs = self.defs;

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

        // Set up scopes: values, callbacks, global, one per exposed namespace,
        // cast, and finally the world. Each may only `use` types from earlier
        // scopes.
        self.push_scope("values".into());
        self.push_scope("callbacks".into());
        self.push_scope("global".into());
        let mut exposed_namespaces: Vec<(ScopeId, &Namespace)> = Vec::new();
        for (name, namespace) in &defs.namespaces {
            if !namespace.ext.exposure().exposed(&global_names) {
                continue;
            }
            let scope: ScopeId = self.scopes.len();
            self.push_scope(names::Name {
                label: names::identifier_to_label(namespace.name),
                external_id: Some(format!("wasm:js/global/{}", namespace.name)),
            });
            self.namespace_scopes.insert(*name, scope);
            exposed_namespaces.push((scope, namespace));
        }
        // wasm:js/cast, per the web preview conventions.
        let cast_scope_id = self.scopes.len();
        self.push_scope("cast".into());
        let world_scope_id = self.scopes.len();
        self.push_scope(names::identifier_to_label(global).into());
        assert!(self.scopes[VALUES].name.label == "values");
        assert!(self.scopes[CALLBACKS].name.label == "callbacks");
        assert!(self.scopes[GLOBAL].name.label == "global");

        self.define_js_values();

        // Find all WebIDL interfaces that are exposed on the current global,
        // and generate resource types for all of them before moving on to
        // their members.
        let mut exposed_interfaces: Vec<(names::Name, &Interface, ScopeId)> = Vec::new();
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
            if interface.ext.has("LegacyFactoryFunction") {
                self.diagnostics.borrow_mut().warning(
                    "legacy-factory-function",
                    *name,
                    "[LegacyFactoryFunction] is not supported",
                );
            }

            // [LegacyNamespace] interfaces go into a different scope instead
            // of wasm:js/global.
            let scope = match interface.ext.get("LegacyNamespace") {
                None => GLOBAL,
                Some(ExtAttrValue::Value(ns)) => {
                    *self.namespace_scopes.get(ns).unwrap_or_else(|| {
                        panic!("{name} has [LegacyNamespace={ns}] but {ns} is not exposed")
                    })
                }
                Some(v) => panic!("unexpected [LegacyNamespace] value {v:?} on {name}"),
            };

            let wit_name = names::identifier_to_name(interface.name, Case::Pascal);
            self.define_resource(
                wit::Resource {
                    name: wit_name.label.clone(),
                    external_id: wit_name.external_id.clone(),
                    parent: None, // TODO(subtyping)
                    members: Vec::new(),
                    docs: self.mdn.owner(interface.name),
                },
                scope,
            );
            exposed_interfaces.push((wit_name, interface, scope));
        }

        // Process the members of each interface and add their functions to their WIT types.
        for (wit_name, interface, scope) in exposed_interfaces.iter() {
            // Some members are not exposed on the current global; filter them out first.
            let exposed_members: Vec<&Member> = interface
                .members
                .iter()
                .filter(|m| m.exposure == Exposure::None || m.exposure.exposed(&global_names))
                .collect();

            let wit_resource_funcs = self.members(
                interface.name,
                &exposed_members,
                Owner::Resource { scope: *scope },
            );
            let Some(DefinedType {
                def: wit::TypeDef::Resource(r),
                ..
            }) = self.defined_types.get_mut().get_mut(&wit_name.label)
            else {
                panic!("{} should be a defined resource type", wit_name.label);
            };
            r.members = wit_resource_funcs;
        }

        // Also process the members of WebIDL namespaces.
        for (scope, namespace) in exposed_namespaces {
            let exposed_members: Vec<&Member> = namespace
                .members
                .iter()
                .filter(|m| m.exposure == Exposure::None || m.exposure.exposed(&global_names))
                .collect();
            self.scopes[scope].docs = self.mdn.owner(namespace.name);
            self.scopes[scope].funcs =
                self.members(namespace.name, &exposed_members, Owner::Namespace);
        }

        // Mirror the contents of the global object as free-standing functions
        // (e.g. import `fetch` at the top level in addition to importing
        // `[method]window.fetch`).
        {
            let global_type = names::identifier_to_label(global);
            let mut next = Some(global);
            while let Some(ident) = next {
                let interface = &defs.interfaces[ident];
                next = interface.parent;
                let mirrored_members: Vec<&Member> = interface
                    .members
                    .iter()
                    .filter(|m| m.exposure == Exposure::None || m.exposure.exposed(&global_names))
                    .filter(|m| {
                        matches!(
                            m.kind,
                            MemberKind::Attribute { .. } | MemberKind::Operation { .. }
                        )
                    })
                    .collect();
                let mut funcs = self.members(interface.name, &mirrored_members, Owner::Global);
                for f in funcs.iter_mut() {
                    // HACK: We want `self` on the global to return the same
                    // type as the global. This happens to be a non-issue for
                    // `window` because `WindowProxy` is typedef'd to `Window`
                    // in the prelude, but workers are not so lucky since
                    // `self` returns `WorkerGlobalScope` when the global has
                    // a name like `DedicatedWorkerGlobalScope`. We just
                    // special-case the parameter here because a WebIDL patch
                    // breaks documentation and so on.
                    if f.name == "self" {
                        f.result = Some(self.defined_type(&global_type));
                    }
                }
                self.scopes[GLOBAL].funcs.extend(funcs);
            }
            let mut seen: BTreeSet<(String, bool)> = BTreeSet::new();
            for f in self.scopes[GLOBAL].funcs.iter() {
                let is_new = seen.insert((f.name.to_ascii_lowercase(), f.annotations.set));
                assert!(is_new, "duplicate func {} in wasm:js/global", f.name);
            }
        }

        // Generate wasm:js/cast functions for each interface, including
        // self-to-self casts.
        let mut resource_from_ident: HashMap<&str, (&str, ScopeId)> = HashMap::new();
        for (wit_name, interface, scope) in exposed_interfaces.iter() {
            resource_from_ident.insert(interface.name, (wit_name.label.as_str(), *scope));
        }
        let mut cast_funcs: Vec<wit::Func> = Vec::new();
        cast_funcs.push(wit::Func {
            name: format!("{ANY}-to-{ANY}"),
            external_id: None,
            annotations: wit::FuncAnnotations::default(),
            params: vec![("value".into(), self.borrow_type(ANY))],
            result: Some(self.defined_type(ANY)),
            docs: "".into(),
        });
        for (wit_name, interface, scope) in exposed_interfaces.iter() {
            let child = wit_name.label.as_str();
            cast_funcs.push(wit::Func {
                name: format!("{child}-to-{child}"),
                external_id: None,
                annotations: wit::FuncAnnotations::default(),
                params: vec![("value".into(), self.borrow_type(child))],
                result: Some(self.defined_type(child)),
                docs: "".into(),
            });

            let mut next = interface.parent;
            while let Some(ident) = next {
                next = defs.interfaces[ident].parent;
                let Some(&(ancestor, ancestor_scope)) = resource_from_ident.get(ident) else {
                    continue;
                };

                cast_funcs.push(wit::Func {
                    name: format!("{child}-to-{ancestor}"),
                    external_id: None,
                    annotations: wit::FuncAnnotations::default(),
                    params: vec![("value".into(), self.borrow_type(child))],
                    result: Some(self.defined_type(ancestor)),
                    docs: "".into(),
                });
                cast_funcs.push(wit::Func {
                    name: format!("{ancestor}-to-{child}"),
                    external_id: None,
                    annotations: wit::FuncAnnotations::default(),
                    params: vec![("value".into(), self.borrow_type(ancestor))],
                    result: Some(self.result_type(Some(self.defined_type(child)), None)),
                    docs: "".into(),
                });

                self.metadata.borrow_mut().add_resource_ancestor(
                    &metadata::Id::new(&self.scopes[*scope].name.label, child),
                    &metadata::Id::new(&self.scopes[ancestor_scope].name.label, ancestor),
                );
            }

            // `any` is the root of the hierarchy.
            cast_funcs.push(wit::Func {
                name: format!("{child}-to-{ANY}"),
                external_id: None,
                annotations: wit::FuncAnnotations::default(),
                params: vec![("value".into(), self.borrow_type(child))],
                result: Some(self.defined_type(ANY)),
                docs: "".into(),
            });
            cast_funcs.push(wit::Func {
                name: format!("{ANY}-to-{child}"),
                external_id: None,
                annotations: wit::FuncAnnotations::default(),
                params: vec![("value".into(), self.borrow_type(ANY))],
                result: Some(self.result_type(Some(self.defined_type(child)), None)),
                docs: "".into(),
            });
            self.metadata.borrow_mut().add_resource_ancestor(
                &metadata::Id::new(&self.scopes[*scope].name.label, child),
                &metadata::Id::new(&self.scopes[VALUES].name.label, ANY),
            );
        }
        self.scopes[cast_scope_id].funcs = cast_funcs;

        // ====================================================================
        // All generation is now done. Move on to building the final package.

        // Move all defined types into their scopes.
        let mut scope_from_type_name: HashMap<String, ScopeId> = HashMap::new();
        for (name, dt) in self.defined_types.take() {
            scope_from_type_name.insert(name, dt.scope);
            self.scopes[dt.scope].types.push(dt.def);
        }

        // Convert each scope to a WIT interface (or the world), with `use`s
        // for every type it references from other scopes.
        let mut interfaces: Vec<wit::Interface> = Vec::new();
        let mut world = wit::World::default();
        let callback_impls = self.callback_impls.take();
        let scopes = std::mem::take(&mut self.scopes);
        let scope_labels: Vec<String> = scopes.iter().map(|s| s.name.label.clone()).collect();
        for (id, scope) in scopes.into_iter().enumerate() {
            // Skip empty namespaces.
            if (GLOBAL < id && id < world_scope_id)
                && scope.types.is_empty()
                && scope.funcs.is_empty()
            {
                continue;
            }

            // Gather all typedefs referenced by the current scope.
            let mut referenced: BTreeSet<String> = BTreeSet::new();
            for td in scope.types.iter() {
                collect_type_names_from_typedef(td, &mut referenced);
            }
            collect_type_names_from_funcs(&mut referenced, scope.funcs.iter());
            if id == world_scope_id {
                for r in callback_impls.iter() {
                    collect_type_names_from_funcs(&mut referenced, r.members.iter());
                }
            }

            // Generate `use` statements for all referenced typedefs.
            let mut uses_by_scope: Vec<Vec<(String, Option<String>)>> = Vec::new();
            uses_by_scope.resize(world_scope_id + 1, Vec::new());
            for name in referenced {
                let from = scope_from_type_name[&name];
                assert!(from <= id);
                if from != id {
                    uses_by_scope[from].push((name, None));
                }
            }
            let mut uses: Vec<wit::Use> = Vec::new();
            for (from, names) in uses_by_scope.into_iter().enumerate() {
                if names.is_empty() {
                    continue;
                }
                uses.push(wit::Use {
                    interface: scope_labels[from].clone(),
                    names,
                });
            }

            // Add definitions to the WIT world (callbacks, mostly).
            if id == world_scope_id {
                assert!(scope.types.is_empty() && scope.funcs.is_empty());
                world.name = scope.name.label;
                world.uses = uses;
                for r in callback_impls {
                    world
                        .exports
                        .push(wit::WorldItem::TypeDef(wit::TypeDef::Resource(r)));
                }
                break;
            }

            world.imports.push(wit::WorldItem::Named {
                name: scope.name.label.clone(),
                external_id: scope.name.external_id,
            });
            interfaces.push(wit::Interface {
                name: scope.name.label,
                docs: scope.docs,
                uses,
                types: scope.types,
                funcs: scope.funcs,
            });
        }

        // Assemble the final package.
        let mut p = wit::Package {
            name: "wasm:js".into(),
            interfaces,
            worlds: vec![world],
        };
        p.sort();
        for name in self.emitted_enums.take() {
            self.metadata.borrow_mut().add_enum(metadata::Enum {
                id: metadata::Id::new(&scope_labels[GLOBAL], names::identifier_to_label(name)),
                values: defs.enums[name]
                    .values
                    .iter()
                    .map(|v| v.to_string())
                    .collect(),
            });
        }
        Some((p, self.metadata.take().finish()))
    }

    fn push_scope(&mut self, name: names::Name) {
        self.scopes.push(Scope {
            name,
            docs: "".into(),
            types: Vec::new(),
            funcs: Vec::new(),
        });
    }

    /// Defines the contents of the wasm:js/values interface, which does not
    /// come from WebIDL.
    fn define_js_values(&mut self) {
        self.define_resource(
            wit::Resource {
                name: ANY.into(),
                external_id: None,
                parent: None,
                members: Vec::new(),
                docs: "".into(),
            },
            VALUES,
        );

        let func = |name: &str, params: Vec<(String, wit::Type)>, result: wit::Type| wit::Func {
            name: name.into(),
            external_id: None,
            annotations: wit::FuncAnnotations::default(),
            params,
            result: Some(result),
            docs: "".into(),
        };
        self.scopes[VALUES].funcs = vec![
            func(
                "typeof",
                vec![("x".into(), self.borrow_type(ANY))],
                self.scalar_type(wit::TypeKind::String),
            ),
            func("undefined", Vec::new(), self.defined_type(ANY)),
            func("null", Vec::new(), self.defined_type(ANY)),
        ];
    }

    // Return the WIT functions for a given interface or namespace.
    fn members(&self, owner: &str, members: &[&Member], owner_kind: Owner) -> Vec<wit::Func> {
        // Group operations into overload sets (in WebIDL order) up front and
        // compute their name suffixes.
        let mut constructor_count = 0;
        let mut overload_suffix_from_index: HashMap<usize, String> = HashMap::new();
        {
            let mut overload_sets: Vec<Vec<usize>> = Vec::new();
            let mut overload_set_index_from_name: HashMap<&str, usize> = HashMap::new();
            for (i, m) in members.iter().enumerate() {
                match &m.kind {
                    MemberKind::Operation {
                        name: Some(name), ..
                    } => {
                        let set = *overload_set_index_from_name.entry(name).or_insert_with(|| {
                            overload_sets.push(Vec::new());
                            overload_sets.len() - 1
                        });
                        overload_sets[set].push(i);
                    }
                    MemberKind::Constructor { .. } => constructor_count += 1,
                    _ => {}
                }
            }
            for set_members in &overload_sets {
                if set_members.len() < 2 {
                    continue;
                }
                let paramses: Vec<Vec<&str>> = set_members
                    .iter()
                    .map(|&i| {
                        let MemberKind::Operation { args, .. } = &members[i].kind else {
                            panic!();
                        };
                        args.iter().map(|arg| arg.name).collect::<Vec<&str>>()
                    })
                    .collect();
                let suffixes = names::overload_suffixes(&paramses);
                for (&member_index, suffix) in set_members.iter().zip(suffixes) {
                    overload_suffix_from_index.insert(member_index, suffix);
                }
            }
        }

        // Convert all members to WIT definitions.
        let is_namespace = owner_kind == Owner::Namespace;
        let mut wit_funcs: Vec<wit::Func> = Vec::new();
        for (i, m) in members.iter().enumerate() {
            let item = format!("{}.{}", owner, m.name().unwrap_or("constructor"));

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
                    self.metadata.borrow_mut().add_constant(metadata::Constant {
                        id: self.metadata_id(
                            owner,
                            owner_kind,
                            names::identifier_to_label(name),
                            &wit::FuncAnnotations::default(),
                        ),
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
                    let mut wit_name = names::identifier_to_name(*name, Case::Camel);
                    let mut original: Option<String> = None;
                    if owner_kind == Owner::Global {
                        (wit_name, original) = self.global_func_name(name, wit_name);
                    }
                    let wit_type_result = match self.type_to_wit(ty, Pos::Result) {
                        Ok(t) => t,
                        Err(e) => {
                            self.diagnostics
                                .borrow_mut()
                                .dropped(e.kind(), item, e.to_string());
                            continue;
                        }
                    };
                    let docs = self.mdn.member(owner, name, *is_static || is_namespace);
                    let getter_annots = wit::FuncAnnotations::getter(*is_static);
                    if let Some(original) = &original {
                        self.metadata.borrow_mut().add_rename(metadata::Rename {
                            id: self.metadata_id(
                                owner,
                                owner_kind,
                                &wit_name.label,
                                &getter_annots,
                            ),
                            original: original.clone(),
                        });
                    }
                    wit_funcs.push(wit::Func {
                        name: wit_name.label.clone(),
                        external_id: wit_name.external_id.clone(),
                        annotations: getter_annots,
                        params: Vec::new(),
                        result: self.fallible_result_type(
                            Some(wit_type_result.clone()),
                            self.infallible.check_getter(owner, name)
                                || matches!(ty, Type::Promise(_)),
                        ),
                        docs: docs.clone(),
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
                        let setter_annots = wit::FuncAnnotations::setter(*is_static);
                        if let Some(original) = original {
                            self.metadata.borrow_mut().add_rename(metadata::Rename {
                                id: self.metadata_id(
                                    owner,
                                    owner_kind,
                                    &wit_name.label,
                                    &setter_annots,
                                ),
                                original,
                            });
                        }
                        wit_funcs.push(wit::Func {
                            name: wit_name.label,
                            external_id: wit_name.external_id,
                            annotations: setter_annots,
                            params: vec![("value".into(), wit_type_param)],
                            result: self.fallible_result_type(
                                None,
                                self.infallible.check_setter(owner, name),
                            ),
                            docs,
                        })
                    }

                    // If `stringifier` is present, then this attribute
                    // will be used for the toString value, which we don't
                    // really care about except to generate a to-string
                    // method.
                    if *stringifier {
                        wit_funcs.push(self.to_string_func(owner))
                    }
                }

                // Operations map to normal component functions / methods.
                MemberKind::Operation {
                    name: ident,
                    args,
                    ret,
                    is_static,
                    special,
                    stringifier,
                } => {
                    if *stringifier {
                        wit_funcs.push(self.to_string_func(owner))
                    }

                    // All operations require a name except stringifiers and
                    // special operations. Stringifiers are always fine (since
                    // they always map to `to-string`) but anonymous special
                    // operations are not.
                    let Some(ident) = ident else {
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

                    let base_wit_name = names::identifier_to_label(*ident);
                    let mut wit_name = match overload_suffix_from_index.get(&i) {
                        Some(suffix) => names::Name {
                            label: format!("{}{}", &base_wit_name, suffix),
                            external_id: Some((*ident).into()),
                        },
                        None => names::identifier_to_name(*ident, Case::Camel),
                    };
                    let mut original: Option<String> = None;
                    if owner_kind == Owner::Global {
                        (wit_name, original) = self.global_func_name(ident, wit_name);
                    }
                    let annotations = match owner_kind {
                        Owner::Resource { .. } => wit::FuncAnnotations::method(*is_static),
                        Owner::Namespace | Owner::Global => wit::FuncAnnotations::default(),
                    };
                    let id = self.metadata_id(owner, owner_kind, &wit_name.label, &annotations);
                    let op_infallible = self.infallible.check_operation(owner, ident)
                        || matches!(ret, Type::Promise(_));
                    let docs = self.mdn.member(owner, ident, *is_static || is_namespace);
                    match self.operation(
                        ident,
                        &wit_name,
                        args,
                        ret,
                        annotations,
                        op_infallible,
                        &docs,
                    ) {
                        Ok((funcs, is_variadic)) => {
                            if let Some(original) = original {
                                self.metadata.borrow_mut().add_rename(metadata::Rename {
                                    id: id.clone(),
                                    original,
                                });
                            }
                            if overload_suffix_from_index.contains_key(&i) {
                                self.metadata.borrow_mut().add_overload(
                                    id.with_name(base_wit_name),
                                    wit_name.label.clone(),
                                );
                            }
                            if is_variadic {
                                self.metadata.borrow_mut().add_variadic(metadata::Variadic {
                                    id,
                                    functions: funcs.iter().map(|f| f.name.clone()).collect(),
                                });
                            }

                            wit_funcs.extend(funcs);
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

                    match self.constructor(owner, args, self.infallible.check_constructor(owner)) {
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

    /// Return the WIT function(s) for a WebIDL operation. Due to our weird
    /// unrolling of variadics, this can return more than one function.
    fn operation(
        &self,
        ident: &str,
        wit_name: &names::Name,
        args: &[Argument],
        ret: &Type,
        annotations: wit::FuncAnnotations,
        infallible: bool,
        docs: &str,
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
        let result = self.fallible_result_type(ok_type, infallible);

        // If we do not have a variadic arg, return just the base function.
        let Some(variadic_arg) = variadic_arg else {
            return Ok((
                vec![wit::Func {
                    name: wit_name.label.clone(),
                    external_id: wit_name.external_id.clone(),
                    annotations,
                    params: fixed_params,
                    result,
                    docs: docs.into(),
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
                result: result.clone(),
                docs: docs.into(),
            });
        }
        Ok((funcs, true))
    }

    /// Return the WIT constructor for a (non-overloaded) WebIDL constructor.
    fn constructor(
        &self,
        owner: &str,
        args: &[Argument],
        infallible: bool,
    ) -> Result<wit::Func, Unsupported> {
        let params = self.params(args, Pos::Param { own: false })?;
        let resource_type = self.defined_type(names::identifier_to_label(owner));
        assert!(resource_type.has_resource);
        Ok(wit::Func {
            name: "constructor".into(),
            external_id: None,
            annotations: wit::FuncAnnotations::constructor(),
            params,
            result: match infallible {
                true => None,
                false => Some(self.result_type(Some(resource_type), Some(self.error_type()))),
            },
            docs: self.mdn.constructor(owner),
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
            docs: "".into(),
        }
    }

    /// Return the type for a WebIDL callback or callback interface, defining
    /// the callback and its impl as necessary.
    fn callback_type(&self, ident: &str, pos: Pos) -> Result<wit::Type, Unsupported> {
        let label = names::identifier_to_label(ident);
        if !self.callback_exists(&label) {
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

    /// Whether a callback with this name has already been defined.
    fn callback_exists(&self, label: &str) -> bool {
        matches!(
            self.defined_types.borrow().get(label),
            Some(DefinedType {
                scope: CALLBACKS,
                ..
            })
        )
    }

    /// Defines a callback and its callback impl if they do not exist. The
    /// impl's `call` method takes `params` and returns
    /// `result<ok_type, error>`.
    fn define_callback(
        &self,
        label: String,
        params: Vec<(String, wit::Type)>,
        ok_type: Option<wit::Type>,
    ) -> Result<(), Unsupported> {
        if self.callback_exists(&label) {
            return Ok(());
        }

        let call_func = wit::Func {
            name: "call".into(),
            external_id: None,
            annotations: wit::FuncAnnotations::method(false),
            params,
            result: Some(self.result_type(ok_type, Some(self.error_type()))),
            docs: "".into(),
        };
        let callback = wit::Resource {
            name: label.clone(),
            external_id: None,
            parent: None,
            members: vec![self.callback_constructor()],
            docs: "".into(),
        };
        let callback_impl = wit::Resource {
            name: label.clone(),
            external_id: None,
            parent: None,
            members: vec![self.callback_constructor(), call_func],
            docs: "".into(),
        };
        self.define_resource(callback, CALLBACKS);
        self.callback_impls.borrow_mut().push(callback_impl);
        self.metadata.borrow_mut().add_callback(label);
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
            self.define_resource(
                wit::Resource {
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
                        docs: self.mdn.member("Promise", "then", false),
                    }],
                    docs: self.mdn.owner("Promise"),
                },
                GLOBAL,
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
                vec![("reason".into(), self.any_type(Pos::Result))],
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

        let mut case_types: Vec<wit::Type> = vec![promise];
        for ft in flattened_types {
            case_types.push(self.type_to_wit(ft, pos)?);
        }
        let union_type = self.define_union(case_types, None, pos);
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
    /// or callback.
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
            Type::Any => self.any_type(pos),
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
                Pos::Result => {
                    let k = self.type_to_wit(k, pos)?;
                    let v = self.type_to_wit(v, pos)?;
                    // The component model does not allow resources in maps.
                    if k.has_resource || v.has_resource {
                        return Err(Unsupported::Unsupported(
                            "record<K, V> containing resources".into(),
                        ));
                    }
                    self.map_type(k, v)
                }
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

        if let Some(t) = self.resource_type(ident, pos) {
            return Ok(t);
        }

        if self.defs.dictionaries.contains_key(ident) {
            return self.dictionary_type(ident, pos);
        }

        // Enums get a WIT type alias (e.g. `type foo-bar = string;`) and have
        // their actual values emitted in the metadata file at the end.
        if let Some(e) = self.defs.enums.get(ident) {
            self.emitted_enums.borrow_mut().insert(e.name);
            let label = names::identifier_to_label(e.name);
            self.define_type(
                wit::TypeDef::Alias {
                    name: label.clone(),
                    ty: self.scalar_type(TK::String),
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
            Some(DefinedType {
                def: wit::TypeDef::Resource(_),
                ..
            })
        ) {
            return None;
        }
        Some(match pos {
            Pos::Param { own: false } => self.borrow_type(wit_name),
            Pos::Param { own: true } | Pos::Result => self.defined_type(wit_name),
        })
    }

    fn any_type(&self, pos: Pos) -> wit::Type {
        self.resource_type(ANY, pos)
            .expect("`any` should be defined")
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

    /// If infallible, just returns ok. Otherwise, returns `result<ok, error>`.
    fn fallible_result_type(&self, ok: Option<wit::Type>, infallible: bool) -> Option<wit::Type> {
        if infallible {
            ok
        } else {
            Some(self.result_type(ok, Some(self.error_type())))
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
                docs: self.mdn.owner(ident),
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
            // Individual fields can fail if their type is unsupported or if
            // their name can't round-trip (since currently we have no
            // equivalent of external-id for record fields). But if the field
            // is optional, we can exclude it without failing the whole
            // dictionary.
            let wit_name = names::identifier_to_name(m.name, Case::Camel);
            let mut ty = match (wit_name.external_id, self.type_to_wit(&m.ty, pos)) {
                (None, Ok(ty)) => ty,

                (_, Err(e)) if m.required => return Err(e),
                (Some(_), _) if m.required => {
                    return Err(Unsupported::Unsupported(format!(
                        "required dictionary field `{}` with unusual name",
                        m.name
                    )));
                }

                (_, Err(e)) => {
                    self.diagnostics.borrow_mut().dropped(
                        e.kind(),
                        format!("{}.{}", dict.name, m.name),
                        "optional dictionary field with unsupported type",
                    );
                    continue;
                }
                (Some(_), _) => {
                    self.diagnostics.borrow_mut().dropped(
                        Unsupported::Unsupported("".into()).kind(),
                        format!("{}.{}", dict.name, m.name),
                        "optional dictionary field with unusual name",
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
        let has_resource = self.defined_types.borrow()[&name].has_resource;
        wit::Type {
            kind: wit::TypeKind::Defined(name),
            has_resource,
        }
    }

    fn borrow_type(&self, name: impl Into<String>) -> wit::Type {
        let name = name.into();
        let has_resource = self.defined_types.borrow()[&name].has_resource;
        wit::Type {
            kind: wit::TypeKind::Borrow(name),
            has_resource,
        }
    }

    fn to_string_func(&self, owner: &str) -> wit::Func {
        wit::Func {
            name: "to-string".into(),
            external_id: None,
            annotations: wit::FuncAnnotations::method(false),
            params: Vec::new(),
            result: Some(self.scalar_type(wit::TypeKind::String)),
            docs: self.mdn.member(owner, "toString", false),
        }
    }

    /// Save a new non-resource type definition. Automatically chooses a scope.
    fn define_type(&self, td: wit::TypeDef, has_resource: bool) {
        assert!(
            !matches!(td, wit::TypeDef::Resource(_)),
            "resources must be defined with define_resource"
        );
        let mut referenced: BTreeSet<String> = BTreeSet::new();
        collect_type_names_from_typedef(&td, &mut referenced);
        let mut scope = GLOBAL;
        {
            let defined_types = self.defined_types.borrow();
            for name in referenced.iter() {
                scope = usize::max(scope, defined_types[name].scope);
            }
        }
        self._save_defined_type(DefinedType {
            def: td,
            has_resource,
            scope,
        });
    }

    /// Save a new resource type definition in the given scope.
    fn define_resource(&self, r: wit::Resource, scope: ScopeId) {
        self._save_defined_type(DefinedType {
            def: wit::TypeDef::Resource(r),
            has_resource: true,
            scope,
        });
    }

    fn _save_defined_type(&self, dt: DefinedType) {
        let mut defined_types = self.defined_types.borrow_mut();
        match defined_types.get(dt.def.name()) {
            Some(existing) => {
                if existing.def != dt.def {
                    self.diagnostics.borrow_mut().error(
                        "type-conflict",
                        dt.def.name(),
                        "two different types were generated with this name",
                    );
                }
            }
            None => {
                defined_types.insert(dt.def.name().clone(), dt);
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
            Type::Named(n) => match self.defs.typedefs.get(n) {
                Some(target) => self.flatten_webidl_union(target, out, nullable),
                None => out.push(t),
            },
            _ => out.push(t),
        }
    }

    /// Returns the metadata ID for a member of the given WebIDL interface or
    /// namespace. `name` is the member's WIT label.
    fn metadata_id(
        &self,
        owner: &str,
        owner_kind: Owner,
        name: impl Into<String>,
        annotations: &wit::FuncAnnotations,
    ) -> metadata::Id {
        let (interface, resource) = match owner_kind {
            Owner::Resource { scope } => (
                self.scopes[scope].name.label.clone(),
                Some(names::identifier_to_label(owner)),
            ),
            Owner::Namespace => (names::identifier_to_label(owner), None),
            Owner::Global => (self.scopes[GLOBAL].name.label.clone(), None),
        };
        let accessor = match (annotations.get, annotations.set) {
            (true, _) => Some(metadata::Accessor::Get),
            (_, true) => Some(metadata::Accessor::Set),
            _ => None,
        };
        metadata::Id {
            interface,
            resource,
            name: name.into(),
            static_: annotations.static_,
            accessor,
        }
    }

    /// Adds the prefix `global-` to a name if it collides with an already-
    /// defined type. Also returns the original label if a rename did occur.
    fn global_func_name(&self, ident: &str, name: names::Name) -> (names::Name, Option<String>) {
        if !self.defined_types.borrow().contains_key(&name.label) {
            return (name, None);
        }

        (
            names::Name {
                label: format!("global-{}", name.label),
                external_id: Some(ident.into()),
            },
            Some(name.label),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Owner {
    Resource { scope: ScopeId },
    Namespace,
    Global,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pos {
    Param {
        /// Whether to pass resources as `own` instead of `borrow`.
        own: bool,
    },
    Result,
}

fn collect_type_names_from_funcs<'a>(
    out: &mut BTreeSet<String>,
    funcs: impl IntoIterator<Item = &'a wit::Func>,
) {
    for f in funcs {
        for (_, param_type) in f.params.iter() {
            collect_type_names_from_type(param_type, out);
        }
        if let Some(result_type) = &f.result {
            collect_type_names_from_type(result_type, out);
        }
    }
}

/// Collects the names of all defined types referenced by a WIT type.
fn collect_type_names_from_type(t: &wit::Type, out: &mut BTreeSet<String>) {
    use wit::TypeKind as TK;

    match &t.kind {
        TK::List(t) | TK::Option(t) => collect_type_names_from_type(t, out),
        TK::Result(v, e) => {
            if let Some(v) = v {
                collect_type_names_from_type(v, out);
            }
            if let Some(e) = e {
                collect_type_names_from_type(e, out);
            }
        }
        TK::Map(k, v) => {
            collect_type_names_from_type(k, out);
            collect_type_names_from_type(v, out);
        }
        TK::Defined(n) | TK::Borrow(n) => {
            out.insert(n.clone());
        }
        _ => {}
    }
}

/// Collects the names of all defined types referenced by a WIT type
/// definition.
fn collect_type_names_from_typedef(td: &wit::TypeDef, out: &mut BTreeSet<String>) {
    match td {
        wit::TypeDef::Resource(r) => collect_type_names_from_funcs(out, r.members.iter()),
        wit::TypeDef::Record { fields, .. } => {
            for (_, ty) in fields.iter() {
                collect_type_names_from_type(ty, out);
            }
        }
        wit::TypeDef::Enum { .. } => {}
        wit::TypeDef::Alias { ty, .. } => collect_type_names_from_type(ty, out),
        wit::TypeDef::Union { cases, .. } => {
            for c in cases.iter() {
                collect_type_names_from_type(&c.ty, out);
            }
        }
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
}

impl Unsupported {
    fn kind(&self) -> &'static str {
        match self {
            Unsupported::Unknown(_) => "unknown",
            Unsupported::Unsupported(_) => "unsupported",
            Unsupported::UnsupportedAsParam(_) => "unsupported-param",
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
        }
    }
}
