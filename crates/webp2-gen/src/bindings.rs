//! Runs wit-bindgen and patches its output.

use std::{collections::HashMap, fs, path::Path, process::Command};

use anyhow::{Context, Result, ensure};
use webidl_wit::metadata::Metadata;

use crate::names;

/// Runs `wit-bindgen` to generate the base Rust bindings. The one resulting
/// file is returned as a string instead of written out to disk.
pub fn run_wit_bindgen(wit_path: &Path, wit: &str, metadata: &Metadata) -> Result<String> {
    let world_name = wit
        .lines()
        .find_map(|l| l.strip_prefix("world ")?.strip_suffix(" {"))
        .context("no world found in WIT")?;

    let dir = tempfile::tempdir()?;
    let mut cmd = Command::new("wit-bindgen");
    cmd.arg("rust")
        .arg(wit_path)
        // Generate stub implementations for all callbacks (which are the only
        // exports in the generated WIT).
        .arg("--stubs")
        .arg("--out-dir")
        .arg(dir.path());

    // Variadics and overloads are not supported yet.
    for v in &metadata.variadics {
        for f in &v.functions {
            cmd.args(["--skip", &v.id.with_name(f).func_name()]);
        }
    }
    for o in &metadata.overloads {
        for f in &o.functions {
            cmd.args(["--skip", &o.id.with_name(f).func_name()]);
        }
    }

    let output = cmd.output().context("failed to run wit-bindgen")?;
    ensure!(
        output.status.success(),
        "wit-bindgen failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let path = dir.path().join(format!("{}.rs", names::module(world_name)));
    let src = fs::read_to_string(&path)?;
    Ok(src)
}

/// Patches the output of wit-bindgen:
///
/// - Resources with parent types get an extra field to store a handle to
///   themselves as their parent (to make repeated casts more efficient).
/// - Methods named `clone` are renamed to `js_clone` to avoid confusion with
///   Rust's conventional `clone`.
/// - Callback impl constructors are changed to private since they are not to
///   be constructed directly by user code.
///
/// Panics if the output doesn't look as expected.
pub fn patch(src: &str, wit: &str, metadata: &Metadata) -> String {
    let rust_type_from_wit_name = names::resource_rust_types(metadata);
    let mut rust_parent_from_rust_type: HashMap<&str, (&str, bool)> = HashMap::new();
    for r in &metadata.hierarchy {
        if let Some(parent_name_wit) = r.ancestors.first() {
            rust_parent_from_rust_type.insert(
                &rust_type_from_wit_name[r.id.name.as_str()],
                (&rust_type_from_wit_name[parent_name_wit.as_str()], false),
            );
        }
    }

    let mut out = String::with_capacity(src.len() + (src.len() / 100));
    let mut current_mod = "";
    let mut js_clones = 0;
    let mut callback_constructors = 0;

    // Tracks the resource type we are currently patching. The tuple is
    // (type name, parent name, did patch initializer). Every time we encounter
    // a new resource type (or the end of the file) this should be None or
    // (did patch initializer) should be true.
    let mut currently_patching_resource_type: Option<(String, &str, bool)> = None;
    let assert_patched_rt_ok = |t: &Option<(String, &str, bool)>| match t {
        Some((_, _, did_patch_initializer)) => assert!(did_patch_initializer),
        None => {}
    };

    let mut lines = src.lines().peekable();
    while let Some(line) = lines.next() {
        // The structure of the file is like:
        //
        // pub mod wasm {
        //   pub mod js {
        //     pub mod callbacks { ... }
        //     pub mod values { ... }
        //     pub mod global { ... }
        //     ...
        //   }
        // }
        //
        // So we can track what module we're currently in every time we see a
        // `pub mod` line.
        if let Some(name) = line.strip_prefix("    pub mod ") {
            current_mod = name.trim_end_matches(" {");
        }

        // Resource type structs are generated like:
        //
        // #[derive(Debug)]
        // #[repr(transparent)]
        // pub struct HtmlDivElement{
        //   handle: _rt::Resource<HtmlDivElement>,
        // }
        if line.trim() == "#[repr(transparent)]" {
            assert_patched_rt_ok(&currently_patching_resource_type);
            currently_patching_resource_type = None;

            let next = lines.peek().unwrap().trim();
            if let Some(name) = next.strip_prefix("pub struct ") {
                let resource_name_rust = name.trim_end_matches('{');
                let resource_fully_qualified = format!("{current_mod}::{resource_name_rust}");
                if let Some((parent, seen)) =
                    rust_parent_from_rust_type.get_mut(resource_fully_qualified.as_str())
                {
                    assert!(!*seen);
                    currently_patching_resource_type =
                        Some((resource_fully_qualified, parent, false));
                    *seen = true;
                }
            }
        }

        // Emit the current line to the output (possibly modifying or dropping
        // it).
        if line.contains("pub fn clone(&self") {
            // All methods named `clone` get renamed to `js_clone`.
            out.push_str(&line.replace("pub fn clone(", "pub fn js_clone("));
            js_clones += 1;
        } else if current_mod == "callbacks" && line.contains("pub fn new(rep: u64") {
            // All callback constructors are made private to user code.
            out.push_str(&line.replace("pub fn new(", "pub(crate) fn new("));
            callback_constructors += 1;
        } else if line.trim() == "#[repr(transparent)]"
            && currently_patching_resource_type.is_some()
        {
            // Drop the #[repr(transparent)] for any resource type structs
            // that we patch.
        } else {
            out.push_str(line);
        }
        out.push('\n');

        // Emit extra code in some cases.
        if let Some((_, parent, did_patch_initializer)) = &mut currently_patching_resource_type {
            if line.trim_start().starts_with("handle: _rt::Resource<") {
                // Insert the `parent` field below the `handle` field.
                out.push_str(&format!(
                    "        pub(crate) parent: ::core::cell::OnceCell<super::{parent}>,\n"
                ));
            } else if line.trim() == "handle: unsafe { _rt::Resource::from_handle(handle) }," {
                // Each resource type gets an initializer like:
                //
                // #[doc(hidden)]
                // pub unsafe fn from_handle(handle: u32) -> Self {
                //   Self {
                //     handle: unsafe { _rt::Resource::from_handle(handle) },
                //   }
                // }
                //
                // This initializer must also be patched to initialize `parent`.
                out.push_str("            parent: ::core::cell::OnceCell::new(),\n");
                *did_patch_initializer = true;
            }
        }
    }
    assert_patched_rt_ok(&currently_patching_resource_type);

    let unpatched_types: Vec<&&str> = rust_parent_from_rust_type
        .iter()
        .filter_map(|(t, (_, seen))| (!*seen).then_some(t))
        .collect();
    let wit_clones = wit
        .lines()
        .filter(|l| l.trim_start().starts_with("clone: func("))
        .count();
    assert!(
        unpatched_types.is_empty(),
        "structs not patched: {unpatched_types:?}"
    );
    assert_eq!(js_clones, wit_clones);
    assert_eq!(callback_constructors, metadata.callbacks.len());

    out
}
