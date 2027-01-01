//! Conversions between WIT names and Rust names.

use std::collections::HashMap;

use heck::{ToSnakeCase, ToUpperCamelCase};
use webidl_wit::metadata::Metadata;

/// The Rust module for a WIT interface, e.g. `web_assembly`.
pub fn module(interface: &str) -> String {
    interface.to_snake_case()
}

/// The Rust type for a WIT type, e.g. `HtmlDivElement`.
pub fn ty(name: &str) -> String {
    name.to_upper_camel_case()
}

/// The Rust name of a cast function, e.g. `html_element_to_element`.
pub fn cast(from: &str, to: &str) -> String {
    format!("{from}-to-{to}").to_snake_case()
}

/// Returns a map from WIT names (e.g. `html-div-element`) to fully-qualified
/// Rust types (e.g. `global::HtmlDivElement`).
pub fn resource_rust_types(metadata: &Metadata) -> HashMap<&str, String> {
    let mut paths = HashMap::new();
    for h in &metadata.hierarchy {
        let path = format!("{}::{}", module(&h.id.interface), ty(&h.id.name));
        let prev = paths.insert(h.id.name.as_str(), path);
        assert!(prev.is_none(), "duplicate resource `{}`", h.id.name);
    }
    paths
}
