use std::io::Write;

use anyhow::Result;

use crate::wit;

pub fn emit(w: &mut impl Write, p: &wit::Package) -> Result<()> {
    writeln!(w, "package {};", p.name)?;
    for i in &p.interfaces {
        writeln!(w)?;
        writeln!(w, "interface {} {{", i.name)?;
        for t in i.types.iter() {
            match t {
                wit::TypeDef::Resource(resource) => {
                    if resource.members.len() == 0 {
                        writeln!(w, "  resource {} {{}}", resource.name)?;
                    } else {
                        writeln!(w, "  resource {} {{", resource.name)?;
                        for f in resource.members.iter() {
                            write!(w, "    ")?;
                            emit_func(w, f)?;
                        }
                        writeln!(w, "  }}")?;
                    }
                }
                wit::TypeDef::Record { name, fields, docs } => todo!(),
                wit::TypeDef::Enum { name, cases, docs } => todo!(),
                wit::TypeDef::Alias { name, ty, docs } => todo!(),
                wit::TypeDef::Union { name, cases, docs } => {
                    writeln!(w, "  union {} {{", name)?;
                    for case in cases.iter() {
                        write!(w, "    {}(", case.name)?;
                        emit_type(w, &case.ty)?;
                        writeln!(w, "),")?;
                    }
                    writeln!(w, "  }}")?;
                }
            }
        }
        for f in i.funcs.iter() {
            emit_func(w, f)?;
        }
        writeln!(w, "}}")?;
    }
    writeln!(w)?;

    Ok(())
}

fn emit_func(w: &mut impl Write, f: &wit::Func) -> Result<()> {
    let static_str = match f.annotations.static_ {
        true => "static ",
        false => "",
    };
    if f.annotations.constructor {
        write!(w, "constructor")?;
    } else if f.annotations.get {
        write!(w, "{}: {}get", f.name, static_str)?;
    } else if f.annotations.set {
        write!(w, "{}: {}set", f.name, static_str)?;
    } else {
        write!(w, "{}: {}func", f.name, static_str)?;
    }
    write!(w, "(")?;
    for (i, (param_name, param_type)) in f.params.iter().enumerate() {
        if i > 0 {
            write!(w, ", ")?;
        }
        write!(w, "{}: ", param_name)?;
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
    match t {
        wit::Type::Bool => write!(w, "bool")?,
        wit::Type::S8 => write!(w, "s8")?,
        wit::Type::U8 => write!(w, "u8")?,
        wit::Type::S16 => write!(w, "s16")?,
        wit::Type::U16 => write!(w, "u16")?,
        wit::Type::S32 => write!(w, "s32")?,
        wit::Type::U32 => write!(w, "u32")?,
        wit::Type::S64 => write!(w, "s64")?,
        wit::Type::U64 => write!(w, "u64")?,
        wit::Type::F32 => write!(w, "f32")?,
        wit::Type::F64 => write!(w, "f64")?,
        wit::Type::String => write!(w, "string")?,
        wit::Type::List(inner) => {
            write!(w, "list<")?;
            emit_type(w, inner)?;
            write!(w, ">")?;
        }
        wit::Type::Option(inner) => {
            write!(w, "option<")?;
            emit_type(w, inner)?;
            write!(w, ">")?;
        }
        wit::Type::Result(p, e) => {
            write!(w, "result<")?;
            emit_opt_type(w, p)?;
            write!(w, ", ")?;
            emit_opt_type(w, e)?;
            write!(w, ">")?;
        }
        wit::Type::Map(k, v) => {
            write!(w, "map<")?;
            emit_type(w, k)?;
            write!(w, ", ")?;
            emit_type(w, v)?;
            write!(w, ">")?;
        }
        wit::Type::Defined(name) => write!(w, "{}", name)?,
        wit::Type::Borrow(name) => {
            write!(w, "borrow<{}>", name)?;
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
