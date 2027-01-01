//! Side information emitted alongside the WIT for use by later stages of
//! bindings generation.

use std::{cmp::Ordering, collections::HashMap, ops::Not};

use serde::{Deserialize, Serialize};

use crate::wit;

#[derive(Serialize, Deserialize, Default)]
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

/// Identifies an item in the WIT, or an item like a constant that would have
/// been in the WIT if it could be expressed there.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Id {
    /// The WIT interface containing the item, e.g. `global`.
    pub interface: String,
    /// The resource the item is a member of, if any, e.g. `element`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The item's own name, e.g. `scroll-to`.
    pub name: String,
    /// Whether the item is a static member of its resource.
    #[serde(rename = "static", default, skip_serializing_if = "Not::not")]
    pub static_: bool,
    /// Whether the item is a getter or setter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessor: Option<Accessor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accessor {
    Get,
    Set,
}

impl Id {
    /// An ID for a type, or anything else directly inside an interface.
    pub fn new(interface: impl Into<String>, name: impl Into<String>) -> Id {
        Id {
            interface: interface.into(),
            resource: None,
            name: name.into(),
            static_: false,
            accessor: None,
        }
    }

    /// The ID of a sibling of this item, e.g. one of the functions that a
    /// variadic was unrolled into.
    pub fn with_name(&self, name: impl Into<String>) -> Id {
        Id {
            name: name.into(),
            ..self.clone()
        }
    }

    /// For functions, returns the desugared component-level name, e.g.
    /// `[method]element.scroll-to` or `[static][get]notification.permission`.
    pub fn func_name(&self) -> String {
        let accessor = match self.accessor {
            None => "",
            Some(Accessor::Get) => "[get]",
            Some(Accessor::Set) => "[set]",
        };
        let name = &self.name;
        match &self.resource {
            Some(r) if self.static_ => format!("[static]{accessor}{r}.{name}"),
            Some(r) => format!("[method]{accessor}{r}.{name}"),
            None => format!("{accessor}{name}"),
        }
    }

    /// Ordering for output: by interface, then resource, then name.
    fn output_cmp(&self, other: &Id) -> Ordering {
        let resource_ord = match (&self.resource, &other.resource) {
            (Some(a), Some(b)) => wit::name_cmp(a, b),
            (a, b) => a.is_some().cmp(&b.is_some()),
        };
        wit::name_cmp(&self.interface, &other.interface)
            .then(resource_ord)
            .then_with(|| wit::name_cmp(&self.name, &other.name))
            .then_with(|| self.static_.cmp(&other.static_))
            .then_with(|| self.accessor.cmp(&other.accessor))
    }
}

#[derive(Default)]
pub struct MetadataBuilder {
    metadata: Metadata,
    overloads_from_id: HashMap<Id, Vec<String>>,
    hierarchy_from_id: HashMap<Id, ResourceHierarchy>,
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

    /// `id` is the ID shared by all overloads, i.e. with the base name.
    pub fn add_overload(&mut self, id: Id, overload_name: impl Into<String>) {
        self.overloads_from_id
            .entry(id)
            .or_default()
            .push(overload_name.into());
    }

    /// Tracks an ancestor for a resource. Because it just pushes
    /// ancestors/descendants, you must call this in order from children to
    /// parents.
    pub fn add_resource_ancestor(&mut self, resource: &Id, ancestor: &Id) {
        self.hierarchy_entry(resource)
            .ancestors
            .push(ancestor.name.clone());
        self.hierarchy_entry(ancestor)
            .descendants
            .push(resource.name.clone());
    }

    fn hierarchy_entry(&mut self, id: &Id) -> &mut ResourceHierarchy {
        self.hierarchy_from_id
            .entry(id.clone())
            .or_insert_with(|| ResourceHierarchy {
                id: id.clone(),
                ancestors: Vec::new(),
                descendants: Vec::new(),
            })
    }

    /// Builds the final metadata, sorting everything so that output is
    /// deterministic. Lists whose order is meaningful (overload and variadic
    /// functions, ancestors, enum values) are left in their original order.
    pub fn finish(mut self) -> Metadata {
        let m = &mut self.metadata;

        m.hierarchy = self.hierarchy_from_id.into_values().collect();
        for h in m.hierarchy.iter_mut() {
            h.descendants.sort_by(|a, b| wit::name_cmp(a, b));
        }
        m.hierarchy.sort_by(|a, b| a.id.output_cmp(&b.id));

        m.overloads = self
            .overloads_from_id
            .into_iter()
            .map(|(id, functions)| Overload { id, functions })
            .collect();
        m.overloads.sort_by(|a, b| a.id.output_cmp(&b.id));
        m.variadics.sort_by(|a, b| a.id.output_cmp(&b.id));
        m.renames.sort_by(|a, b| a.id.output_cmp(&b.id));
        m.constants.sort_by(|a, b| a.id.output_cmp(&b.id));
        m.enums.sort_by(|a, b| a.id.output_cmp(&b.id));
        m.callbacks.sort_by(|a, b| wit::name_cmp(a, b));

        self.metadata
    }
}

#[derive(Serialize, Deserialize)]
pub struct ResourceHierarchy {
    /// The resource itself, e.g. `HTML-element` in `global`.
    pub id: Id,
    /// Resource names of all ancestors, nearest first and ending in `any`, e.g.
    /// `["element", "node", "event-target", "any"]`. Empty for `any` itself.
    pub ancestors: Vec<String>,
    /// Resource names of all descendants, e.g.
    /// `["HTML-image-element", ...]`.
    pub descendants: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Variadic {
    /// The function before unrolling, e.g. with the name `before`. There is no
    /// function with this ID in the WIT.
    pub id: Id,
    /// The WIT labels of the unrolled functions, by increasing argument count,
    /// e.g. `["before-0", "before-1", ...]`. Their IDs are otherwise the same.
    pub functions: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Overload {
    /// The function before overloads were split up, e.g. with the name
    /// `scroll-to`. There may be no function with this ID in the WIT.
    pub id: Id,
    /// The WIT labels of the overloads that were actually emitted, in WebIDL
    /// order, e.g. `["scroll-to-options", "scroll-to-x-y"]`. Their IDs are
    /// otherwise the same.
    pub functions: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Rename {
    /// The function as it is in the WIT, e.g. with the name `global-document`.
    pub id: Id,
    /// The label it would have had without the collision, e.g. `document`.
    pub original: String,
}

#[derive(Serialize, Deserialize)]
pub struct Constant {
    /// The constant, e.g. `ELEMENT-NODE` on the resource `node`. Constants are
    /// not in the WIT, and their interface might not be either.
    pub id: Id,
    /// The WIT type of the constant, e.g. `u16`.
    #[serde(rename = "type")]
    pub ty: String,
    /// The value of the constant. All WebIDL constants are integers in
    /// practice.
    pub value: i64,
}

#[derive(Serialize, Deserialize)]
pub struct Enum {
    /// The enum's type in the WIT, e.g. `scroll-behavior` in `global`.
    pub id: Id,
    pub values: Vec<String>,
}
