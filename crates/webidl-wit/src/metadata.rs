//! Side information emitted alongside the WIT for use by later stages of
//! bindings generation.

use serde::Serialize;

#[derive(Serialize, Default)]
pub struct Metadata {
    /// Operations that were variadic in WebIDL and have been unrolled into
    /// `name-0` through `name-N`.
    pub variadics: Vec<Variadic>,
    /// WebIDL constants, which are not emitted to WIT so that bindings can
    /// emit language-native constants instead.
    pub constants: Vec<Constant>,
    /// WebIDL enums, which are also basically just constants (but strings this
    /// time).
    pub enums: Vec<Enum>,
    /// The inheritance hierarchy of resources, for wasm:js/cast functions.
    /// Every (resource, ancestor) pair has a `{resource}-to-{ancestor}`
    /// upcast and a fallible `{ancestor}-to-{resource}` downcast.
    pub hierarchy: Vec<ResourceHierarchy>,
}

#[derive(Serialize)]
pub struct ResourceHierarchy {
    /// The WIT interface containing the resource, e.g. `global`.
    pub interface: String,
    /// The resource name, e.g. `HTML-element`.
    pub resource: String,
    /// Resource names of all WebIDL ancestors, nearest first, e.g.
    /// `["element", "node", "event-target"]`.
    pub ancestors: Vec<String>,
    /// Resource names of all WebIDL descendants, e.g.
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
