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
                wit::TypeDef::Record { .. } => todo!(),
                wit::TypeDef::Enum { .. } => todo!(),
                wit::TypeDef::Alias { .. } => todo!(),
                wit::TypeDef::Union {
                    name,
                    cases,
                    docs: _,
                } => {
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
        TK::Result(p, e) => {
            write!(w, "result<")?;
            emit_opt_type(w, p)?;
            write!(w, ", ")?;
            emit_opt_type(w, e)?;
            write!(w, ">")?;
        }
        TK::Map(k, v) => {
            write!(w, "map<")?;
            emit_type(w, k)?;
            write!(w, ", ")?;
            emit_type(w, v)?;
            write!(w, ">")?;
        }
        TK::Defined(name) => write!(w, "{}", name)?,
        TK::Borrow(name) => {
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
