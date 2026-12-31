//! Side information emitted alongside the WIT for use by later stages of
//! bindings generation.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap},
};

use serde::Serialize;

use crate::wit;

#[derive(Serialize, Default)]
pub struct Metadata {
    /// Operations that were variadic in WebIDL and have been unrolled into
    /// `name-0` through `name-N`.
    pub variadics: Vec<Variadic>,
    /// Overloaded operations that were split into one function per overload.
    pub overloads: Vec<Overload>,
    /// Items that were renamed to avoid a name collision. Bindings can choose
    /// to restore the original name if there is no actual conflict.
    pub renames: Vec<Rename>,
    /// WebIDL constants, which are not emitted to WIT so that bindings can
    /// emit language-native constants instead.
    pub constants: Vec<Constant>,
    /// WebIDL enums, which are also basically just constants (but strings this
    /// time).
    pub enums: Vec<Enum>,
    /// Names of callback resource types in the WIT.
    pub callbacks: Vec<String>,
    /// The inheritance hierarchy of resources, for wasm:js/cast functions.
    /// Every (resource, ancestor) pair has a `{resource}-to-{ancestor}`
    /// upcast and a fallible `{ancestor}-to-{resource}` downcast. Every
    /// resource in the hierarchy also has an infallible self-to-self cast. The
    /// root of the hierarchy is always `any` from wasm:js/values.
    pub hierarchy: Vec<ResourceHierarchy>,
}

#[derive(Default)]
pub struct MetadataBuilder {
    metadata: Metadata,
    overloads_from_name: HashMap<(String, Option<String>, String), Vec<String>>,
    hierarchy_from_resource: BTreeMap<String, ResourceHierarchy>,
}

impl MetadataBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_constant(&mut self, c: Constant) {
        self.metadata.constants.push(c);
    }

    pub fn add_enum(&mut self, e: Enum) {
        self.metadata.enums.push(e);
    }

    pub fn add_callback(&mut self, name: String) {
        self.metadata.callbacks.push(name);
    }

    pub fn add_variadic(&mut self, v: Variadic) {
        self.metadata.variadics.push(v)
    }

    pub fn add_rename(&mut self, r: Rename) {
        self.metadata.renames.push(r);
    }

    pub fn add_overload(
        &mut self,
        interface: String,
        resource: Option<String>,
        base_name: impl Into<String>,
        overload_name: impl Into<String>,
    ) {
        self.overloads_from_name
            .entry((interface, resource, base_name.into()))
            .or_default()
            .push(overload_name.into());
    }

    /// Tracks an ancestor for a resource. Because it just pushes
    /// ancestors/descendants, you must call this in order from children to
    /// parents.
    pub fn add_resource_ancestor(
        &mut self,
        interface: &str,
        resource: &str,
        ancestor_interface: &str,
        ancestor: &str,
    ) {
        self.hierarchy_entry(interface, resource)
            .ancestors
            .push(ancestor.into());
        self.hierarchy_entry(ancestor_interface, ancestor)
            .descendants
            .push(resource.into());
    }

    fn hierarchy_entry(&mut self, interface: &str, resource: &str) -> &mut ResourceHierarchy {
        self.hierarchy_from_resource
            .entry(resource.into())
            .or_insert_with(|| ResourceHierarchy {
                interface: interface.into(),
                resource: resource.into(),
                ancestors: Vec::new(),
                descendants: Vec::new(),
            })
    }

    /// Builds the final metadata, sorting everything so that output is
    /// deterministic. Lists whose order is meaningful (overload and variadic
    /// functions, ancestors, enum values) are left in their original order.
    pub fn finish(mut self) -> Metadata {
        let m = &mut self.metadata;

        m.hierarchy = self.hierarchy_from_resource.into_values().collect();
        for h in m.hierarchy.iter_mut() {
            h.descendants.sort_by(|a, b| wit::name_cmp(a, b));
        }
        sort_items(&mut m.hierarchy);

        m.overloads = self
            .overloads_from_name
            .into_iter()
            .map(|((interface, resource, base), overloads)| Overload {
                interface,
                resource,
                name: base,
                functions: overloads,
            })
            .collect();
        sort_items(&mut m.overloads);
        sort_items(&mut m.variadics);
        sort_items(&mut m.renames);
        sort_items(&mut m.constants);
        m.enums.sort_by(|a, b| wit::name_cmp(&a.name, &b.name));
        m.callbacks.sort_by(|a, b| wit::name_cmp(a, b));

        self.metadata
    }
}

/// A metadata item that lives in a WIT interface and possibly a resource.
trait Item {
    /// (interface, resource, name)
    fn key(&self) -> (&str, Option<&str>, &str);
}

impl Item for ResourceHierarchy {
    fn key(&self) -> (&str, Option<&str>, &str) {
        (&self.interface, Some(&self.resource), "")
    }
}

impl Item for Overload {
    fn key(&self) -> (&str, Option<&str>, &str) {
        (&self.interface, self.resource.as_deref(), &self.name)
    }
}

impl Item for Variadic {
    fn key(&self) -> (&str, Option<&str>, &str) {
        (&self.interface, self.resource.as_deref(), &self.name)
    }
}

impl Item for Rename {
    fn key(&self) -> (&str, Option<&str>, &str) {
        (&self.interface, None, &self.name)
    }
}

impl Item for Constant {
    fn key(&self) -> (&str, Option<&str>, &str) {
        (&self.interface, self.resource.as_deref(), &self.name)
    }
}

/// Sorts items by interface -> resource -> name.
fn sort_items<T: Item>(items: &mut [T]) {
    items.sort_by(|a, b| {
        let (a_interface, a_resource, a_name) = a.key();
        let (b_interface, b_resource, b_name) = b.key();
        let resource_ord = match (a_resource, b_resource) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some(a), Some(b)) => wit::name_cmp(a, b),
        };
        wit::name_cmp(a_interface, b_interface)
            .then(resource_ord)
            .then_with(|| wit::name_cmp(a_name, b_name))
    });
}

#[derive(Serialize)]
pub struct ResourceHierarchy {
    /// The WIT interface containing the resource, e.g. `global`.
    pub interface: String,
    /// The resource name, e.g. `HTML-element`.
    pub resource: String,
    /// Resource names of all ancestors, nearest first and ending in `any`, e.g.
    /// `["element", "node", "event-target", "any"]`. Empty for `any` itself.
    pub ancestors: Vec<String>,
    /// Resource names of all descendants, e.g.
    /// `["HTML-image-element", ...]`.
    pub descendants: Vec<String>,
}

#[derive(Serialize)]
pub struct Variadic {
    /// The WIT interface containing the function, e.g. `global`.
    pub interface: String,
    /// The resource the function belongs to, if any, e.g. `child-node`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The base name of the function before unrolling, e.g. `before`.
    pub name: String,
    /// The WIT labels of the unrolled functions, by increasing argument count,
    /// e.g. `["before-0", "before-1", ...]`.
    pub functions: Vec<String>,
}

#[derive(Serialize)]
pub struct Overload {
    /// The WIT interface containing the functions, e.g. `global`.
    pub interface: String,
    /// The resource the functions belong to, if any, e.g. `element`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The base name shared by all overloads, e.g. `scroll-to`.
    pub name: String,
    /// The WIT labels of the overloads that were actually emitted, in WebIDL
    /// order, e.g. `["scroll-to-options", "scroll-to-x-y"]`.
    pub functions: Vec<String>,
}

#[derive(Serialize)]
pub struct Rename {
    /// The WIT interface containing the function, e.g. `global`.
    pub interface: String,
    /// The function's label in the WIT, e.g. `global-document`.
    pub name: String,
    /// The label it would have had without the collision, e.g. `document`.
    pub original: String,
}

#[derive(Serialize)]
pub struct Constant {
    /// The WIT interface the constant belongs to, e.g. `global`.
    pub interface: String,
    /// The resource the constant belongs to, if any, e.g. `node`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The name of the constant, e.g. `ELEMENT-NODE`.
    pub name: String,
    /// The WIT type of the constant, e.g. `u16`.
    #[serde(rename = "type")]
    pub ty: String,
    /// The value of the constant. All WebIDL constants are integers in
    /// practice.
    pub value: i64,
}

#[derive(Serialize)]
pub struct Enum {
    /// The enum's component-level name, e.g. `scroll-behavior`. Can be found
    /// in the wasm:js/global interface.
    pub name: String,
    pub values: Vec<String>,
}
