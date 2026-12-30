use std::{fmt, io::Write};

use anyhow::Result;

use crate::wit;

const KEYWORDS: &[&str] = &[
    "use",
    "type",
    "func",
    "u8",
    "u16",
    "u32",
    "u64",
    "s8",
    "s16",
    "s32",
    "s64",
    "f32",
    "f64",
    "char",
    "resource",
    "own",
    "borrow",
    "record",
    "flags",
    "variant",
    "union",
    "enum",
    "bool",
    "string",
    "option",
    "result",
    "future",
    "stream",
    "error-context",
    "list",
    "map",
    "as",
    "from",
    "static",
    "interface",
    "tuple",
    "world",
    "import",
    "export",
    "package",
    "constructor",
    "include",
    "with",
    "async",
];

/// Wrapper type that automatically escapes keywords with `%`.
struct Id<'a>(&'a str);

impl fmt::Display for Id<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if KEYWORDS.contains(&self.0) {
            write!(f, "%")?;
        }
        write!(f, "{}", self.0)
    }
}

pub fn emit(w: &mut impl Write, p: &wit::Package) -> Result<()> {
    writeln!(w, "// Documentation in this file is from MDN Web Docs")?;
    writeln!(
        w,
        "// (https://developer.mozilla.org) by Mozilla Contributors, licensed under"
    )?;
    writeln!(
        w,
        "// CC-BY-SA 2.5 (https://creativecommons.org/licenses/by-sa/2.5/)."
    )?;
    writeln!(w)?;
    writeln!(w, "package {};", p.name)?;
    for i in &p.interfaces {
        writeln!(w)?;
        emit_docs(w, "", &i.docs)?;
        writeln!(w, "interface {} {{", Id(&i.name))?;
        for u in i.uses.iter() {
            emit_use(w, u)?;
        }
        for t in i.types.iter() {
            emit_typedef(w, "", t)?;
        }
        for f in i.funcs.iter() {
            emit_func(w, "  ", f)?;
        }
        writeln!(w, "}}")?;
    }
    for world in &p.worlds {
        writeln!(w)?;
        writeln!(w, "world {} {{", Id(&world.name))?;
        for u in world.uses.iter() {
            emit_use(w, u)?;
        }
        for item in world.imports.iter() {
            emit_world_item(w, "import", item)?;
        }
        for item in world.exports.iter() {
            emit_world_item(w, "export", item)?;
        }
        writeln!(w, "}}")?;
    }
    writeln!(w)?;

    Ok(())
}

fn emit_world_item(w: &mut impl Write, keyword: &str, item: &wit::WorldItem) -> Result<()> {
    match item {
        wit::WorldItem::Named { name, external_id } => {
            emit_external_id(w, "  ", external_id)?;
            writeln!(w, "  {} {};", keyword, Id(name))?;
        }
        wit::WorldItem::TypeDef(def) => emit_typedef(w, &format!("{keyword} "), def)?,
    }
    Ok(())
}

/// Emits a type definition. `prefix` goes before the keyword, e.g. "export ".
fn emit_typedef(w: &mut impl Write, prefix: &str, t: &wit::TypeDef) -> Result<()> {
    match t {
        wit::TypeDef::Resource(r) => {
            emit_docs(w, "  ", &r.docs)?;
            emit_external_id(w, "  ", &r.external_id)?;
            if r.members.len() == 0 {
                writeln!(w, "  {}resource {} {{}}", prefix, Id(&r.name))?;
            } else {
                writeln!(w, "  {}resource {} {{", prefix, Id(&r.name))?;
                for f in r.members.iter() {
                    emit_func(w, "    ", f)?;
                }
                writeln!(w, "  }}")?;
            }
        }
        wit::TypeDef::Record { name, fields, docs } => {
            emit_docs(w, "  ", docs)?;
            writeln!(w, "  {}record {} {{", prefix, Id(name))?;
            for (field_name, field_type) in fields.iter() {
                write!(w, "    {}: ", Id(field_name))?;
                emit_type(w, field_type)?;
                writeln!(w, ",")?;
            }
            writeln!(w, "  }}")?;
        }
        wit::TypeDef::Enum { .. } => todo!(),
        wit::TypeDef::Alias { name, ty } => {
            write!(w, "  {}type {} = ", prefix, Id(name))?;
            emit_type(w, ty)?;
            writeln!(w, ";")?;
        }
        wit::TypeDef::Union { name, cases } => {
            writeln!(w, "  {}union {} {{", prefix, Id(name))?;
            for case in cases.iter() {
                write!(w, "    {}(", Id(&case.name))?;
                emit_type(w, &case.ty)?;
                writeln!(w, "),")?;
            }
            writeln!(w, "  }}")?;
        }
    }
    Ok(())
}

fn emit_use(w: &mut impl Write, u: &wit::Use) -> Result<()> {
    write!(w, "  use {}.{{", Id(&u.interface))?;
    for (i, (name, alias)) in u.names.iter().enumerate() {
        if i > 0 {
            write!(w, ", ")?;
        }
        write!(w, "{}", Id(name))?;
        if let Some(alias) = alias {
            write!(w, " as {}", Id(alias))?;
        }
    }
    writeln!(w, "}};")?;
    Ok(())
}

fn emit_docs(w: &mut impl Write, indent: &str, docs: &str) -> Result<()> {
    for line in docs.lines() {
        if line.is_empty() {
            writeln!(w, "{indent}///")?;
        } else {
            writeln!(w, "{indent}/// {line}")?;
        }
    }
    Ok(())
}

fn emit_external_id(w: &mut impl Write, indent: &str, id: &Option<String>) -> Result<()> {
    if let Some(id) = id {
        writeln!(w, "{indent}@external-id(\"{id}\")")?;
    }
    Ok(())
}

fn emit_func(w: &mut impl Write, indent: &str, f: &wit::Func) -> Result<()> {
    emit_docs(w, indent, &f.docs)?;
    emit_external_id(w, indent, &f.external_id)?;
    write!(w, "{indent}")?;
    let static_str = match f.annotations.static_ {
        true => "static ",
        false => "",
    };
    if f.annotations.constructor {
        write!(w, "constructor")?;
    } else if f.annotations.get {
        write!(w, "{}: {}get", Id(&f.name), static_str)?;
    } else if f.annotations.set {
        write!(w, "{}: {}set", Id(&f.name), static_str)?;
    } else {
        write!(w, "{}: {}func", Id(&f.name), static_str)?;
    }
    write!(w, "(")?;
    for (i, (param_name, param_type)) in f.params.iter().enumerate() {
        if i > 0 {
            write!(w, ", ")?;
        }
        write!(w, "{}: ", Id(param_name))?;
        emit_type(w, param_type)?;
    }
    write!(w, ")")?;
    if let Some(result) = &f.result {
        write!(w, " -> ")?;
        emit_type(w, result)?;
    }
    writeln!(w, ";")?;
    Ok(())
}

fn emit_type(w: &mut impl Write, t: &wit::Type) -> Result<()> {
    use wit::TypeKind as TK;

    match &t.kind {
        TK::Bool => write!(w, "bool")?,
        TK::S8 => write!(w, "s8")?,
        TK::U8 => write!(w, "u8")?,
        TK::S16 => write!(w, "s16")?,
        TK::U16 => write!(w, "u16")?,
        TK::S32 => write!(w, "s32")?,
        TK::U32 => write!(w, "u32")?,
        TK::S64 => write!(w, "s64")?,
        TK::U64 => write!(w, "u64")?,
        TK::F32 => write!(w, "f32")?,
        TK::F64 => write!(w, "f64")?,
        TK::String => write!(w, "string")?,
        TK::List(inner) => {
            write!(w, "list<")?;
            emit_type(w, inner)?;
            write!(w, ">")?;
        }
        TK::Option(inner) => {
            write!(w, "option<")?;
            emit_type(w, inner)?;
            write!(w, ">")?;
        }
        TK::Result(p, e) => match (p, e) {
            (None, None) => write!(w, "result")?,
            (Some(p), None) => {
                write!(w, "result<")?;
                emit_type(w, p)?;
                write!(w, ">")?;
            }
            (p, Some(_)) => {
                write!(w, "result<")?;
                emit_opt_type(w, p)?;
                write!(w, ", ")?;
                emit_opt_type(w, e)?;
                write!(w, ">")?;
            }
        },
        TK::Map(k, v) => {
            write!(w, "map<")?;
            emit_type(w, k)?;
            write!(w, ", ")?;
            emit_type(w, v)?;
            write!(w, ">")?;
        }
        TK::Defined(name) => write!(w, "{}", Id(name))?,
        TK::Borrow(name) => {
            write!(w, "borrow<{}>", Id(name))?;
        }
    }
    Ok(())
}

fn emit_opt_type(w: &mut impl Write, t: &Option<Box<wit::Type>>) -> Result<()> {
    match t {
        Some(t) => emit_type(w, t)?,
        None => write!(w, "_")?,
    }
    Ok(())
}
