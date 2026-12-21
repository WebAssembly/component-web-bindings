//! Side information emitted alongside the WIT for use by later stages of
//! bindings generation.

use serde::Serialize;

#[derive(Serialize, Default)]
pub struct Metadata {
    /// Operations that were variadic in WebIDL and have been unrolled into
    /// `name-0` through `name-N`.
    pub variadics: Vec<Variadic>,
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
