//! The format of MDN_DOCS.json, which contains the summaries of MDN pages. It is
//! produced by vendor_mdn.sh and keyed by WebIDL name, e.g. `Node/appendChild`.
//!
//! All lookups return Markdown, or an empty string if MDN has no such page.

use std::collections::HashMap;

use serde::Deserialize;

#[derive(Deserialize)]
pub struct MdnDocs {
    pages: HashMap<String, Page>,
}

#[derive(Deserialize)]
struct Page {
    path: String,
    summary: String,
}

impl MdnDocs {
    /// Docs for an interface, namespace, or dictionary.
    pub fn owner(&self, owner: &str) -> String {
        self.first(&[owner.into()])
    }

    pub fn constructor(&self, owner: &str) -> String {
        self.first(&[format!("{owner}/{owner}")])
    }

    /// Docs for an attribute or operation. Members of WebIDL namespaces are
    /// considered static.
    pub fn member(&self, owner: &str, name: &str, is_static: bool) -> String {
        let suffix = if is_static { "_static" } else { "" };
        let mut keys = vec![format!("{owner}/{name}{suffix}")];
        // Some interfaces share members with another interface via a mixin, but
        // MDN only documents them on the other interface.
        let fallback = match owner {
            "WebGL2RenderingContext" => Some("WebGLRenderingContext"),
            "OffscreenCanvasRenderingContext2D" => Some("CanvasRenderingContext2D"),
            "Int8Array" | "Uint8Array" | "Uint8ClampedArray" | "Int16Array" | "Uint16Array"
            | "Int32Array" | "Uint32Array" | "Float16Array" | "Float32Array" | "Float64Array"
            | "BigInt64Array" | "BigUint64Array" => Some("TypedArray"),
            _ => None,
        };
        if let Some(fallback) = fallback {
            keys.push(format!("{fallback}/{name}{suffix}"));
        }
        // For event handler attributes, e.g. `onclick`, MDN documents the
        // events and not the attributes.
        if let Some(event) = name.strip_prefix("on") {
            keys.push(format!("{owner}/{event}_event"));
            let fallbacks: &[&str] = match owner {
                // Everything that includes GlobalEventHandlers.
                "Window" | "Document" | "HTMLElement" | "SVGElement" | "MathMLElement" => {
                    &["Element", "HTMLElement", "HTMLMediaElement"]
                }
                // Everything else that includes WindowEventHandlers.
                "HTMLBodyElement" | "HTMLFrameSetElement" | "SVGSVGElement" => &["Window"],
                _ => &[],
            };
            for fallback in fallbacks {
                keys.push(format!("{fallback}/{event}_event"));
            }
        }
        self.first(&keys)
    }

    /// Returns the docs for the first page that exists.
    fn first(&self, keys: &[String]) -> String {
        for key in keys {
            if let Some(page) = self.pages.get(key) {
                return format!(
                    "{}\n\n[MDN](https://developer.mozilla.org/en-US/docs/{})",
                    page.summary, page.path
                );
            }
        }
        String::new()
    }
}
